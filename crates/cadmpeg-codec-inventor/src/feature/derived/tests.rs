// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;

use super::{parse_component, parse_source};
use crate::feature::PmDcFeaturePropertyPayload;
use crate::layout::pm_dc_derived_component_fields as fields;
use crate::test_support::test_fixtures::{content, content_at, push_u32};

fn component() -> Vec<u8> {
    let mut bytes = content(4);
    push_u32(&mut bytes, u32::MAX);
    for value in [1, 2, 3, 4] {
        push_u32(&mut bytes, 0x8000_0000 | value);
    }
    push_u32(&mut bytes, fields::MARKER_VALUE);
    push_u32(&mut bytes, fields::COUNT_VALUE);
    push_u32(&mut bytes, 0x8000_0005);
    bytes
}

fn parsed(
    bytes: &[u8],
    source: bool,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service()).expect("context");
    if source {
        parse_source(&ctx, root, version)
    } else {
        parse_component(&ctx, root, version)
    }
}

#[test]
fn native_component_wire_cannot_add_an_unchecked_list_count() {
    let value = parsed(&component(), false, 19).expect("component");
    let mut wire = json::to_value(value).expect("serialize");
    wire["kind"]["definition"]["count"] = 1.into();
    assert!(json::from_value::<PmDcFeaturePropertyPayload>(wire).is_err());
}

#[test]
fn segment_major_16_source_loss_names_variable_component_questions() {
    assert!(super::native_source_loss(&[], 0).expect("count").is_none());
    assert!(super::native_source_loss(&[], 1).is_err());
    for version in [16, 19] {
        let label = json::from_value(cadmpeg_core::json!({
            "id": "inventor:pmdc:feature-label#generated-0",
            "segment_token": "generated", "record_ordinal": 0,
            "type_id": "2ba4482bd2115864600074b79b49ebb0", "save_version_major": version,
            "header": {"header_value": 0, "header_id": 0, "values": [0, 0],
                "owner": {"index": 2, "qualified": true},
                "parent": {"index": 0, "qualified": false},
                "next": {"index": 0, "qualified": false}},
            "index": 1, "name": "", "class_id": super::CLASS_ID,
            "participants": {"marker": 2, "references": []}
        }))
        .expect("derived label");
        let note = super::native_source_loss(std::slice::from_ref(&label), 0)
            .expect("count")
            .expect("native source loss");
        assert_eq!(
            note.code,
            crate::loss::InventorLossCode::FeatureDerivedSourceNative
                .note("native source")
                .code
        );
        assert_eq!(note.message.contains("segment-major-16"), version == 16);
        if version == 16 {
            assert!(note.message.ends_with("1 segment-major-16 component(s) retain variable lists with unresolved bounds and roles, source-body selection, and placement."));
        }
        assert!(super::native_source_loss(&[label], 1)
            .expect("count")
            .is_none());
    }
}

#[test]
fn external_document_names_one_path_leaf_and_rejects_stems_and_ties() {
    let references = [
        ("inventor:ufrx:external-reference#0", r"C:\parts\Source.ipt"),
        ("inventor:ufrx:external-reference#1", "library/Other.ipt"),
    ];
    assert_eq!(
        super::external_document(Some("Solid1::Source.ipt"), references),
        Some("inventor:ufrx:external-reference#0")
    );
    assert_eq!(
        super::external_document(Some("solid1::source.ipt"), references),
        Some("inventor:ufrx:external-reference#0")
    );
    assert_eq!(
        super::external_document(Some("Source.ipt"), references),
        Some("inventor:ufrx:external-reference#0")
    );
    assert_eq!(
        super::external_document(Some("Solid1::Source"), references),
        None
    );
    assert_eq!(super::external_document(Some("Solid1"), references), None);
    assert_eq!(
        super::external_document(
            Some("Solid1::GEHÄUSE.ipt"),
            [(
                "inventor:ufrx:external-reference#0",
                r"C:\parts\Gehäuse.ipt"
            )]
        ),
        Some("inventor:ufrx:external-reference#0")
    );
    assert_eq!(super::external_document(None, references), None);
    let tied = [
        ("inventor:ufrx:external-reference#0", r"a\Source.ipt"),
        ("inventor:ufrx:external-reference#1", "b/Source.ipt"),
    ];
    assert_eq!(
        super::external_document(Some("Body::Source.ipt"), tied),
        None
    );
}

fn component_record_bytes(
    source_index: u32,
    refs: &[u32],
    name_prefix: u32,
    name: &str,
    trailer: u32,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    for value in [0x8000_0002_u32, 0x6200, 0x8000_0003, source_index, 0x45, 3] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&0x3000_0002_u32.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(refs.len()).expect("ref count").to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    for reference in refs {
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
    bytes.extend_from_slice(&name_prefix.to_le_bytes());
    let units: Vec<u16> = name.encode_utf16().collect();
    bytes.extend_from_slice(&u32::try_from(units.len()).expect("len").to_le_bytes());
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&0x8000_0004_u32.to_le_bytes());
    bytes.extend_from_slice(&trailer.to_le_bytes());
    bytes
}

#[test]
fn component_source_index_accepts_only_complete_derived_component_records() {
    let parse = |bytes: &[u8]| {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("context");
        super::component_source_index(&ctx, root, 17).expect("no limit error")
    };
    let valid = component_record_bytes(1424, &[0x8000_0009], 0, "Part.ipt:1", 0);
    assert_eq!(parse(&valid), Some(1424));
    assert_eq!(
        parse(&component_record_bytes(1424, &[], 0, "Part.ipt:1", 0)),
        None
    );
    assert_eq!(
        parse(&component_record_bytes(
            1424,
            &[0x8000_0009],
            1,
            "Part.ipt:1",
            0
        )),
        None
    );
    assert_eq!(
        parse(&component_record_bytes(1424, &[0x8000_0009], 0, "", 0)),
        None
    );
    assert_eq!(
        parse(&component_record_bytes(
            1424,
            &[0x8000_0009],
            0,
            "Part.ipt:1",
            1
        )),
        None
    );
    assert_eq!(parse(&valid[..valid.len() - 1]), None);
    let mut trailing = valid;
    trailing.push(0);
    assert_eq!(parse(&trailing), None);
}

#[test]
fn derived_parser_dispatches_malformed_v19_component_for_issue_reporting() {
    let mut bytes = component();
    let count_offset = crate::layout::pm_dc_content_header::LEN + fields::COUNT;
    bytes[count_offset..count_offset + 4].copy_from_slice(&1_u32.to_le_bytes());
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("context");
    let parse_fn = super::parser(super::COMPONENT_TYPE, 19)
        .expect("v19 component type must dispatch for issue reporting");
    assert!(matches!(
        parse_fn.parse(&ctx, root, 19),
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn null_references_are_read_from_version_18_and_refused_in_version_16() {
    let read = |bytes: &[u8], source, version| match parsed(bytes, source, version) {
        Ok(payload) => {
            let crate::feature::PmDcFeaturePropertyKind::Derived { definition } = payload.kind
            else {
                panic!("version {version}: derived record")
            };
            let indices = definition.references();
            Some(indices.iter().map(|reference| reference.index()).collect())
        }
        Err(cadmpeg_core::CodecError::Malformed(_)) => None,
        Err(error) => panic!("version {version}: {error}"),
    };
    let mut source = content_at(4, 16, &[]);
    push_u32(&mut source, 0);
    assert_eq!(read(&source, true, 16), None::<Vec<u32>>);
    for version in 18..=31 {
        let stamps = usize::from(version >= 23) + usize::from(version >= 25);
        let mut source = content_at(4, version, &[-1, -1][..stamps]);
        push_u32(&mut source, 0);
        assert_eq!(read(&source, true, version), Some(vec![0]));

        let mut component = content_at(4, version, &[]);
        push_u32(&mut component, u32::MAX);
        for value in [0x8000_0001, 0, 0x8000_0003, 0x8000_0004] {
            push_u32(&mut component, value);
        }
        for value in [fields::MARKER_VALUE, fields::COUNT_VALUE, 0] {
            push_u32(&mut component, value);
        }
        if version >= 21 {
            push_u32(&mut component, 0);
        }
        assert_eq!(read(&component, false, version), Some(vec![1, 0, 3, 4, 0]));
    }
}
