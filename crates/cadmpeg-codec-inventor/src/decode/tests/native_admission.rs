// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_fixtures::rename_root_stream;
use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::bytes::push_fields;

use crate::container::InventorContainer;
use crate::decode::rse_native_projection;
use crate::decode::{
    admit_assembly_placement, decode_container, project_preview_asset, Rejections,
};

use crate::assembly::{
    AssemblyInventory, AssemblyPlacement, OCCURRENCE_GROUNDING_TYPE, OCCURRENCE_TYPE,
    PLACEMENT_TYPE_CA,
};
use crate::compact_matrix::CompactMatrix;
use crate::loss::InventorLossCode;
use crate::native::ufrx::UfrxRecord;
use crate::native::AssemblyOccurrence;
use crate::native::{AssemblyOccurrenceRecord, AssemblyPlacementRecordWire, StructuralIssueRecord};
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::rse::{RecordFrameState, SegmentBulkState, SegmentKind};
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, fixture_with_ufrx, primary_envelope_fixture,
    primary_envelope_fixture_with_amdc_design_version, with_ufrx,
};
use crate::test_support::test_fixtures::{push_u16, push_u32, push_utf16};
use crate::InventorCodec;

#[test]
fn assembly_occurrence_native_record_refuses_entity_limit_before_creation() {
    let inventory = AssemblyInventory {
        every_occurrence_record_read: true,
        instances: Vec::new(),
        occurrences: vec![AssemblyOccurrence {
            segment_token: "segment".into(),
            record_ordinal: 1,
            header_value: 0,
            header_id: 0,
            next_reference: 0,
            flags: 0,
            owner_reference: 0,
            node_index: 0,
            state: [0; 2],
            ordinal_key: 0,
            related_references: Vec::new(),
            child_reference: 0,
            occurrence_id: 0,
        }],
        placements: Vec::new(),
        representations: Vec::new(),
        visibility_unread: 0,
        visibility_off: Vec::new(),
        groundings: Vec::new(),
        issues: Vec::new(),
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("build the decode context");
    AssemblyOccurrenceRecord::from_occurrence(&ctx, &inventory.occurrences[0])
        .expect("admitted occurrence");
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("limited context");
    assert!(matches!(
        AssemblyOccurrenceRecord::from_occurrence(&ctx, &inventory.occurrences[0]),
        Err(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.operation == "admit Inventor native assembly occurrence"
    ));
}

#[test]
fn assembly_placement_native_record_refuses_entity_limit_before_creation() {
    let suffix = [1_u8];
    let inventory = AssemblyInventory {
        every_occurrence_record_read: true,
        instances: Vec::new(),
        occurrences: Vec::new(),
        placements: vec![AssemblyPlacement {
            segment_token: "segment".into(),
            record_ordinal: 1,
            header_id: 0,
            owner_reference: 0,
            attribute_reference: 0,
            state: 0,
            transform_prefix: false,
            transform: CompactMatrix::try_new(0, 0, |_| Ok(cadmpeg_ir::scalar::FiniteReal::ZERO))
                .expect("finite matrix"),
            branch: 0,
            graphics_state: 0,
            occurrence_id: 0,
            graphics_index: 0,
            object_reference: 0,
            suffix: View::over_retained(&suffix),
        }],
        representations: Vec::new(),
        visibility_unread: 0,
        visibility_off: Vec::new(),
        groundings: Vec::new(),
        issues: Vec::new(),
    };
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (limited, _) =
        DecodeContext::from_root_bytes(&[], &arena, &policy).expect("limited context");
    let wire = AssemblyPlacementRecordWire::from_placement(&inventory.placements[0]);
    assert!(matches!(
        admit_assembly_placement(&limited, wire, &mut Vec::new()),
        Err(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.operation == "admit Inventor native assembly placement"
    ));
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("build the decode context");
    let wire = AssemblyPlacementRecordWire::from_placement(&inventory.placements[0]);
    assert!(admit_assembly_placement(&ctx, wire, &mut Vec::new())
        .expect("admit the assembly placement")
        .is_some());
}

#[test]
fn preview_asset_refuses_entity_limit_before_creation() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    assert!(matches!(
        project_preview_asset(&ctx, &mut 0_u64, 0, "inventor:property:value#1-0-17", b"image", "image/png"),
        Err(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.operation == "admit Inventor preview asset entity"
    ));
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("build the decode context");
    let asset = project_preview_asset(
        &ctx,
        &mut 0_u64,
        0,
        "inventor:property:value#1-0-17",
        b"image",
        "image/png",
    )
    .expect("admitted preview");
    assert_eq!(asset.id.as_str(), "inventor:document:asset#preview-0");
    assert_eq!(
        asset
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("inventor:property:value#1-0-17")
    );
}

#[test]
fn preview_asset_charges_its_retained_copy() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 4;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    assert!(matches!(
        project_preview_asset(&ctx, &mut 0_u64, 0, "inventor:property:value#1-0-17", b"image", "image/png"),
        Err(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::RetainedBytes
                && limit.operation == "retain Inventor preview asset"
    ));
}

#[test]
fn native_rse_projection_refuses_entity_limit_at_record_creation() {
    let bytes = primary_envelope_fixture();
    let arena = DecodeArena::new();
    let (setup_ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("fixture fits service policy");
    let container = InventorContainer::open(&setup_ctx, root).expect("fixture container");
    assert_eq!(container.rse.databases.len(), 1);
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (limited_ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("decode context");
    assert!(matches!(
        rse_native_projection::project(&limited_ctx, &container),
        Err(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.operation == "admit Inventor native structural records"
    ));
    assert!(rse_native_projection::project(&setup_ctx, &container).is_ok());
    assert!(decode_container(
        &setup_ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        root,
        &container
    )
    .is_ok());
}

#[test]
fn native_validation_accepts_decoded_external_references() {
    let bytes = fixture_with_ufrx(&external_references_stream());
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("Inventor fixture decodes");
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("build the decode context");
    let findings = InventorCodec
        .validate_native(&ctx, decoded.ir(), None)
        .expect("Inventor native validation succeeds");
    // `external_references_stream()` deliberately includes an empty external
    // identity at ordinal 0 (`("", 7)`), which surfaces as a
    // `ufrx-external-reference-0` / `document_id` finding (also asserted below),
    // and omits the `segment_registry` stream.
    let unexpected = findings
        .iter()
        .filter(|finding| {
            let expected_external_ref = finding.message.contains("ufrx-external-reference-0")
                && finding.message.contains("document_id");
            let expected_missing_registry = finding.rule.as_str()
                == "inventor/validate.native-records"
                && finding.entity.as_deref()
                    == Some("inventor:rse:structural-issue#segment_registry");
            !(expected_external_ref || expected_missing_registry)
        })
        .collect::<Vec<_>>();
    assert!(
        unexpected.is_empty(),
        "unexpected native validation findings: {unexpected:#?}"
    );
}

#[test]
fn empty_external_identity_does_not_fail_file_decode() {
    let bytes = fixture_with_ufrx(&external_references_stream());
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("invalid external identity must not fail file decode");
    assert_ufrx_issue(decoded.ir(), "ufrx-external-reference-0", "document_id");
    let losses = &decoded.report().losses;
    assert!(!losses
        .iter()
        .any(|loss| loss.code == InventorLossCode::UfrxTableMalformed.kind()));
    let given_up = losses
        .iter()
        .filter(|loss| loss.message.contains("inventor:ufrx:external-reference#0"))
        .collect::<Vec<_>>();
    assert_eq!(given_up.len(), 1);
    assert_eq!(
        given_up[0].code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    let namespace = decoded
        .ir()
        .native
        .namespace_any("inventor")
        .expect("native namespace");
    let ufrx = UfrxRecord::read(&crate::native::test_ctx(), namespace)
        .expect("admitted UFRx arenas agree");
    assert_eq!(ufrx.external_references().len(), 1);
    assert_eq!(ufrx.external_references()[0].ordinal(), 1);
    assert_eq!(ufrx.external_references()[0].reference_id, 8);
}

#[test]
fn nonfinite_assembly_placement_transform_is_rejected_at_parse() {
    let bytes = primary_envelope_fixture();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("container fixture");
    let mut container = InventorContainer::open(&ctx, root).expect("container fixture");
    let mut payload = vec![0; 15];
    payload.extend_from_slice(&0_u16.to_le_bytes());
    payload.extend_from_slice(&0_u16.to_le_bytes());
    payload.extend_from_slice(&f64::INFINITY.to_le_bytes());
    let segment = &mut container.rse.segments[0];
    segment.kind = SegmentKind::AmGraphics;
    let SegmentBulkState::Framed(bulk) = &mut segment.bulk else {
        panic!("framed fixture");
    };
    let RecordFrameState::Framed(table) = &mut bulk.records else {
        panic!("record fixture");
    };
    table.records[0].type_id = [
        0xa2, 0x63, 0x71, 0xca, 0xd0, 0x11, 0xb2, 0xd3, 0x00, 0x08, 0xbf, 0xbb, 0x21, 0xed, 0xdc,
        0x09,
    ];
    table.records[0].payload = View::over_retained(&payload);
    let decoded = decode_container(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        root,
        &container,
    )
    .expect("invalid placement must not fail decode");
    let namespace = decoded
        .ir
        .native
        .namespace_any("inventor")
        .expect("native namespace");
    let issues = namespace
        .arena_as::<RecordIssue>("assembly_record_issues")
        .expect("assembly issues");
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].family, RecordIssueFamily::Assembly);
    assert!(issues[0].detail.contains("finite"), "{:?}", issues[0]);
    assert!(namespace
        .arena_as::<serde_json::Value>("assembly_placements")
        .expect("placements")
        .is_empty());
    assert!(super::validation_findings(&decoded.ir)
        .iter()
        .any(|finding| finding.message.contains(&issues[0].detail)));
}

/// What the losses of an assembly say of its one listed occurrence, 7, that has
/// no `AmDc` occurrence and whose reference sets state bit `0x2000`. The first
/// record of its `AmDc` and of its `AmGraphics` segment is replaced, then
/// `edit` changes the container.
fn loss_of_an_unplaced_occurrence(
    records: [Option<([u8; 16], &[u8])>; 2],
    edit: impl FnOnce(&mut InventorContainer<'_>),
) -> String {
    let (mut ufrx, _) = crate::external_reference::tests::fixture_for_kind(15, true);
    // The state of the reference, and the reference id of the occurrence.
    for (from, to) in [
        ("u16:1 u16:2 31*16", "u16:8192 u16:0"),
        ("u32:1 u32:7 u32:42", "u32:7"),
    ] {
        let mut fields = [Vec::new(), Vec::new()];
        push_fields(&mut fields[0], from);
        push_fields(&mut fields[1], to);
        let at = ufrx
            .windows(fields[0].len())
            .position(|window| window == fields[0])
            .expect("the fields of the fixture");
        ufrx[at..at + 4].copy_from_slice(&fields[1]);
    }
    let bytes = with_ufrx(
        primary_envelope_fixture_with_amdc_design_version(
            &acis_sphere_kernel_stream(21_800),
            &[([0x11; 16], vec![0; 4])],
            18,
        ),
        &ufrx,
    );
    let payloads = records.map(|record| record.map(|(type_id, bytes)| (type_id, bytes.to_vec())));
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("container fixture");
    let mut container = InventorContainer::open(&ctx, root).expect("container fixture");
    let segments = &mut container.rse.segments;
    let design = segments
        .iter()
        .position(|segment| segment.kind == SegmentKind::AmDc)
        .expect("the AmDc segment");
    let graphics = usize::from(design == 0);
    segments[graphics].kind = SegmentKind::AmGraphics;
    for (index, payload) in [design, graphics].into_iter().zip(&payloads) {
        let Some((type_id, payload)) = payload else {
            continue;
        };
        let SegmentBulkState::Framed(bulk) = &mut segments[index].bulk else {
            panic!("framed fixture");
        };
        let RecordFrameState::Framed(table) = &mut bulk.records else {
            panic!("record fixture");
        };
        table.records[0].type_id = *type_id;
        table.records[0].payload = View::over_retained(payload);
    }
    edit(&mut container);
    let decoded = decode_container(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        root,
        &container,
    )
    .expect("assembly decode");
    let given_up = decoded
        .body
        .losses
        .iter()
        .filter(|loss| {
            loss.message
                .contains("inventor:assembly:instance#7 given up")
        })
        .map(|loss| loss.message.clone())
        .collect::<Vec<_>>();
    assert_eq!(given_up.len(), 1, "{given_up:?}");
    given_up.concat()
}

#[test]
fn an_occurrence_is_stated_as_not_placed_only_when_every_record_is_read() {
    // A placement of occurrence 8 without a suffix, which its record refuses.
    let mut refused = Vec::new();
    push_fields(&mut refused, "00*15 u16:0 u16:0");
    for row in 0..4 {
        for column in 0..4 {
            refused.extend_from_slice(&f64::from(u8::from(row == column)).to_le_bytes());
        }
    }
    push_fields(&mut refused, "00*2 u32:8 u32:2147483649 u32:0 u32:0 u32:8");
    let mut admitted = refused.clone();
    admitted.push(0);

    let not_placed = "no AmGraphics placement names the occurrence";
    let missing = "AmDc occurrence is missing or ambiguous";
    let read = |records| loss_of_an_unplaced_occurrence(records, |_| {});
    for (design, graphics, expected) in [
        (None, None, not_placed),
        (Some((OCCURRENCE_GROUNDING_TYPE, &[][..])), None, not_placed),
        (
            None,
            Some((PLACEMENT_TYPE_CA, admitted.as_slice())),
            not_placed,
        ),
        (None, Some((PLACEMENT_TYPE_CA, refused.as_slice())), missing),
        (None, Some((PLACEMENT_TYPE_CA, &[][..])), missing),
        (Some((OCCURRENCE_TYPE, &[][..])), None, missing),
    ] {
        let message = read([design, graphics]);
        assert!(message.contains(expected), "{message}");
    }
    for kind in [SegmentKind::AmDc, SegmentKind::AmGraphics] {
        let unframed = loss_of_an_unplaced_occurrence([None, None], |container| {
            for segment in &mut container.rse.segments {
                if segment.kind == kind {
                    segment.bulk = SegmentBulkState::Malformed("synthetic".into());
                }
            }
        });
        assert!(unframed.contains(missing), "{kind:?}: {unframed}");
        let absent = loss_of_an_unplaced_occurrence([None, None], |container| {
            container
                .rse
                .segments
                .retain(|segment| segment.kind != kind);
        });
        assert!(absent.contains(missing), "{kind:?}: {absent}");
    }
}

#[test]
fn rejected_placement_digest_records_its_source_and_keeps_later_placements() {
    let wire = cadmpeg_core::json!({
        "id": "inventor:assembly:placement#segment-1", "segment_token": "segment", "record_ordinal": 1,
        "header_id": 0, "owner_reference": 0, "attribute_reference": 0, "state": 0,
        "transform_prefix": false, "transform_encoding": [0, 0],
        "transform": [[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],
        "branch": 0, "graphics_state": 0, "occurrence_id": 1, "graphics_index": 0,
        "object_reference": 0, "suffix_len": 48, "suffix_sha256": "invalid"
    });
    let mut issues = Vec::new();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("build the decode context");
    let bad: AssemblyPlacementRecordWire = json::from_value(wire.clone()).expect("wire fixture");
    assert!(admit_assembly_placement(&ctx, bad, &mut issues)
        .expect("admit the assembly placement")
        .is_none());
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].segment_token.as_str(), "segment");
    assert_eq!(issues[0].record_ordinal, 1);
    assert!(issues[0].detail.contains("suffix_sha256"));
    let mut wire = wire;
    wire["suffix_sha256"] = cadmpeg_core::json!("0".repeat(64));
    let good = json::from_value(wire).expect("wire fixture");
    assert!(admit_assembly_placement(&ctx, good, &mut issues)
        .expect("admit the assembly placement")
        .is_some());
    assert_eq!(issues.len(), 1);
}

fn assert_ufrx_issue(ir: &cadmpeg_ir::document::CadIr, scope: &str, field: &str) {
    let namespace = ir
        .native
        .namespace_any("inventor")
        .expect("native namespace");
    let issues = namespace
        .arena_as::<StructuralIssueRecord>("structural_issues")
        .expect("structural issues");
    let issue = issues
        .iter()
        .find(|issue| issue.scope == scope)
        .expect("rejected record has an issue");
    assert!(issue.detail.contains(field), "{}", issue.detail);
    assert!(super::validation_findings(ir)
        .iter()
        .any(|finding| finding.message.contains(scope) && finding.message.contains(field)));
}

fn external_references_stream() -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in [
        11, 23, 31, 19, 12, 18, 1, 2, 4, 2, 1, 3, 1, 2, 6, 2, 2, 5, 0, 1, 2, 0, 0, 0, 0,
    ] {
        push_u16(&mut bytes, value);
    }
    bytes.extend_from_slice(&[0; 32]);
    push_utf16(&mut bytes, "");
    push_fields(&mut bytes, "00*48 u32:0 00*16");
    push_utf16(&mut bytes, "assembly.iam");
    push_fields(&mut bytes, "u16:0 u32:0 u32:0 00*4");
    push_utf16(&mut bytes, "Default");
    push_fields(
        &mut bytes,
        "00*4 u16:0 u32:3 u16:0 u16:1 u32:1 u32:0 u32:0 u32:2",
    );
    push_utf16(&mut bytes, "References");
    push_u32(&mut bytes, 0);
    for (path, id) in [("", 7), ("part.ipt", 8)] {
        push_utf16(&mut bytes, path);
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        push_utf16(&mut bytes, "");
        push_u16(&mut bytes, 0);
        push_utf16(&mut bytes, "");
        push_fields(&mut bytes, "u32:0 u16:0 u16:0 00*32");
        for value in [id, 0, 12, 4] {
            push_u32(&mut bytes, value);
        }
    }
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    bytes
}

#[test]
fn protein_admission_keeps_later_assets_and_rejections() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("build the decode context");
    let mut issues = Rejections::default();
    let assets = ["bad.bin", "assets/InstanceProperties.bin"]
        .into_iter()
        .filter_map(|entry_name| {
            let wire = json::from_value(cadmpeg_core::json!({
                "id": "asset", "entry_name": entry_name, "ordinal": 3,
                "asset": { "ordinal": 3, "logical_offset": 0, "schema": "GenericSchema",
                    "guid": "asset-guid", "base": "", "asset_lib_id": "", "properties": {} }
            }))
            .expect("Protein asset wire fixture");
            crate::decode::admit_protein_asset(&ctx, wire, &mut issues)
                .expect("admit the Protein asset")
        })
        .collect::<Vec<_>>();
    assert_eq!(assets.len(), 1);
    assert_eq!(issues.issues.len(), 1);
    assert_eq!(issues.issues[0].scope, "asset");
    assert!(issues.issues[0].detail.contains("entry_name"));
    let rejections = ["bad.bin", "assets/InstanceProperties.bin"]
        .into_iter()
        .filter_map(|entry_name| {
            crate::decode::admit_protein_rejection(
                &ctx,
                crate::native::protein::ProteinRejectionRecordWire {
                    id: "rejection".into(),
                    entry_name: entry_name.into(),
                    ordinal: 4,
                    detail: "invalid record".into(),
                },
                &mut issues,
            )
            .expect("admit the Protein rejection")
        })
        .collect::<Vec<_>>();
    assert_eq!(rejections.len(), 1);
    assert_eq!(issues.issues.len(), 2);
    assert_eq!(
        issues
            .records
            .iter()
            .map(|(record, _)| record.as_str())
            .collect::<Vec<_>>(),
        ["asset", "rejection"]
    );
    assert_eq!(issues.issues[1].scope, "rejection");
    assert!(issues.issues[1].detail.contains("entry_name"));
}

#[test]
fn malformed_optional_ufrx_is_a_warning_without_weakening_required_links() {
    // Schema 15 with a three-entry section-version table, which §8 needs to
    // hold at least five entries.
    let bytes = fixture_with_ufrx(&[15, 0, 3, 0, 1, 0, 1, 0, 1, 0]);
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("bounded optional table");
    let ctx = crate::native::test_ctx();
    let findings = InventorCodec
        .validate_native(&ctx, decoded.ir(), None)
        .expect("validation");
    let finding = findings
        .iter()
        .find(|finding| finding.message.contains("UFRxDoc stream is malformed"))
        .expect("table diagnostic");
    assert_eq!(finding.severity, cadmpeg_ir::report::Severity::Warning);
    let mut broken = decoded.ir().clone();
    broken
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("inventor"))
        .arenas_mut()
        .remove("segment_pairs");
    let findings = InventorCodec
        .validate_native(&ctx, &broken, None)
        .expect("required arena validation");
    assert!(findings.iter().any(|finding| {
        finding.severity == cadmpeg_ir::report::Severity::Error
            && finding.rule.as_str() == "inventor/validate.native-arenas"
            && finding.message.contains("missing arenas")
    }));
    assert!(decoded.report().losses.iter().any(|loss| loss.code
        == cadmpeg_ir::unknown::part::record_unreadable_kind()
        && loss.message.contains("ufrx")));
}

#[test]
fn ufrx_count_above_the_decoder_bound_is_undecoded() {
    let mut ufrx = vec![15, 0];
    ufrx.extend_from_slice(&300_u16.to_le_bytes());
    ufrx.extend(std::iter::repeat_n(1_u8, 600));
    let bytes = fixture_with_ufrx(&ufrx);
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("a default decode admits the stream");
    let ufrx_losses = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.message.contains("ufrx-stream"))
        .collect::<Vec<_>>();
    assert_eq!(ufrx_losses.len(), 1, "{ufrx_losses:#?}");
    assert_eq!(
        ufrx_losses[0].code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert!(
        ufrx_losses[0].message.contains("decoder's bound 256"),
        "{}",
        ufrx_losses[0].message
    );
}

#[test]
fn property_section_in_an_unread_code_page_is_undecoded() {
    let value = b"abc\0";
    let section_size = 8 + 2 * 8 + 8 + 8 + 4;
    let mut set = Vec::new();
    push_fields(
        &mut set,
        "u16:0xfffe u16:0 u32:0x00020006 00*16 u32:1 e0 85 9f f2 f9 4f 68 10 ab 91 08 00 2b \
             27 b3 d9 u32:48",
    );
    set.extend_from_slice(&u32::try_from(section_size).expect("fits").to_le_bytes());
    set.extend_from_slice(&2_u32.to_le_bytes());
    for (id, offset) in [(1_u32, 24_u32), (2, 32)] {
        set.extend_from_slice(&id.to_le_bytes());
        set.extend_from_slice(&offset.to_le_bytes());
    }
    push_fields(&mut set, "u16:2 u16:0 u16:65000 u16:0 u16:0x001e u16:0");
    set.extend_from_slice(&u32::try_from(value.len()).expect("fits").to_le_bytes());
    set.extend_from_slice(value);
    let mut bytes = fixture_with_ufrx(&set);
    rename_root_stream(&mut bytes, "ZProperty");
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("a default decode admits the property set");
    let set_losses = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.message.contains("stream=\"inventor:ZProperty\""))
        .collect::<Vec<_>>();
    let [loss] = set_losses.as_slice() else {
        panic!("one loss for the set's section: {set_losses:#?}");
    };
    assert_eq!(
        loss.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert!(
        loss.message.starts_with("part property-section "),
        "{loss:?}"
    );
    assert!(
        loss.message
            .contains(&format!("offset=48 length={section_size}")),
        "{loss:?}"
    );
    assert!(loss.message.contains("OLE code page 65000"), "{loss:?}");
    let sets = decoded
        .ir()
        .native
        .namespace_any("inventor")
        .expect("Inventor namespace")
        .arena_as::<crate::native::PropertySetRecord>("property_sets")
        .expect("the readable property set");
    let [set] = sets.as_slice() else {
        panic!("one set is retained: {sets:#?}");
    };
    assert_eq!(set.path, "ZProperty");
    assert_eq!(set.section_count, 0);
}
