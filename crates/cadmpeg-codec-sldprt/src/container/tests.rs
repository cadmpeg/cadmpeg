// SPDX-License-Identifier: Apache-2.0
//! Outer-container detect, scan, inspect, and partition-selection tests.

use cadmpeg_core::container::ContainerRole;
use cadmpeg_test_support::bytes::set_fields;

use std::io::Cursor;

use cadmpeg_core::decode::{
    u64_from_index, DecodeArena, DecodeContext, DecodePolicy, InspectOptions, ResourceDimension,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence};

use crate::container::{self, Block, BlockName, CompoundStream, Section};
use crate::SldprtCodec;

use super::{
    compound_paths_are_sldprt, looks_like_sldprt, CompoundStreams, NativeMarkers,
    COMPOUND_FILE_MAGIC, MARKER,
};
use crate::test_support::container::anchored_cache_cell;
use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_colliding_sites;
use crate::test_support::container::synthetic_sldprt;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_body;

fn compound(streams: Vec<CompoundStream>) -> CompoundStreams {
    CompoundStreams {
        streams,
        ..CompoundStreams::default()
    }
}

#[test]
fn probe_x84_wrapped_double_length_admits_overflowed_cache_cell() {
    let mut bytes = [0_u8; 27];
    let l = 0x8000_0002_u32;
    bytes[10..14].copy_from_slice(&l.wrapping_mul(2).to_le_bytes());
    bytes[14..18].copy_from_slice(&(l / 2).to_le_bytes());
    bytes[18..22].copy_from_slice(&l.to_le_bytes());
    bytes[22..26].copy_from_slice(&1_u32.to_le_bytes());
    bytes[26] = b'A'.rotate_left(4);
    assert!(super::try_cache_cell(&bytes, 0).is_none());
}

#[test]
fn cache_cell_counts_against_entity_limit() {
    let mut source = outer_header();
    source.extend(anchored_cache_cell(100, 9, "Contents/DisplayLists", 0));
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (ctx, root) = DecodeContext::from_root_bytes(&source, &arena, &policy).unwrap();
    let Err(error) = container::scan(&ctx, root) else {
        panic!("expected cache-cell entity refusal");
    };
    let CodecError::ResourceLimit(limit) = error else {
        panic!("expected cache-cell entity refusal");
    };
    assert_eq!(limit.dimension, ResourceDimension::Entities);
    assert_eq!(limit.limit, 0);
    assert_eq!(limit.operation, "admit SLDPRT cache cell");
}

fn utf16_envelope_with_replacements() -> Vec<u8> {
    let mut payload = vec![0xff, 0xfe];
    for unit in "<swSolidWorks>".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    for _ in 0..1000 {
        payload.extend_from_slice(&0xd800_u16.to_le_bytes());
    }
    for unit in "</swSolidWorks>".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload
}

#[test]
fn container_scan_preserves_utf16_envelope() {
    let payload = utf16_envelope_with_replacements();
    let mut source = outer_header();
    source.extend(make_block(0x43, "Contents/SolidWorks", &payload));
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&source, &arena, &DecodePolicy::service()).unwrap();
    let scan = container::scan(&ctx, root).unwrap();
    let decoded = container::xml_text_checked(&payload).expect("UTF-16LE envelope decodes lossily");
    assert_eq!(
        decoded.text.as_ref(),
        format!("<swSolidWorks>{}</swSolidWorks>", "\u{FFFD}".repeat(1000))
    );
    assert!(decoded.utf16_damaged);
    assert_eq!(
        container::solidworks_envelope(&scan),
        Some(&container::SolidWorksEnvelope::default())
    );
    assert_eq!(scan.solidworks.utf16_damaged, vec!["Contents/SolidWorks"]);
}

#[test]
fn site_keys_use_outer_container_identity() {
    let first = Block {
        offset: 100,
        type_id: 0,
        comp_sz: 0,
        section: BlockName::Named(cadmpeg_ir::stream_name!("Contents/Config-0-Partition")),
        family: container::PayloadFamily::Parasolid,
        payload: Vec::new(),
        ps_streams: Vec::new(),
        ps_probe_capped: false,
    };
    let second = Block {
        offset: 200,
        section: first.section.clone(),
        ..first.clone()
    };
    assert_ne!(
        Section::Block(&first).site_key(),
        Section::Block(&second).site_key()
    );

    let compound = CompoundStream {
        path: cadmpeg_ir::stream_name!("Contents/Config-0-Partition"),
        directory_id: 300,
        start_sector: 0,
        payload: Vec::new(),
        decoded_payload: None,
        ps_streams: Vec::new(),
        ps_probe_capped: false,
        count_mismatch: None,
    };
    assert_eq!(Section::Compound(&compound).site_key(), "compound@300");
}

fn are_sldprt(paths: &[&str]) -> bool {
    compound_paths_are_sldprt(|test| paths.iter().any(|path| test(path)))
}

#[test]
fn compound_paths_identify_a_part_by_information_stream_or_header_and_features() {
    assert!(are_sldprt(&["Contents", "ISolidWorksInformation"]));
    assert!(are_sldprt(&[
        "Header2",
        "Contents",
        "Contents/Config-3-ResolvedFeatures",
    ]));
    assert!(are_sldprt(&["header2", "contents/x-resolvedfeatures",]));
    assert!(!are_sldprt(&["Header2", "Contents/Config-0"]));
    assert!(!are_sldprt(&["Contents/Config-0-ResolvedFeatures"]));
    assert!(!are_sldprt(&[
        "Other/Header2",
        "Contents/-ResolvedFeatures",
    ]));
    assert!(!are_sldprt(
        &["Header2", "Other/Config-0-ResolvedFeatures",]
    ));
    assert!(are_sldprt(&["DWG/DWG_HEADER"]));
    assert!(are_sldprt(&["DWG/DWG_HEADER__ZLB"]));
    assert!(are_sldprt(&["SheetPreviews/SheetNames"]));
}

/// The block marker alone does not identify a native file: the outer header
/// states version 4 (spec §1.1).
#[test]
fn a_native_prefix_states_version_four() {
    let mut prefix = b"PXR-USDC".to_vec();
    prefix.extend_from_slice(&[0; 8]);
    prefix.extend_from_slice(&MARKER);
    let mut native = vec![1, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0];
    native.extend_from_slice(&MARKER);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &native,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("root");
    assert!(!looks_like_sldprt(&ctx, &prefix).expect("probe"));
    assert!(looks_like_sldprt(&ctx, &native).expect("probe"));
}

fn synthetic_compound_with_storage(name: &str) -> Vec<u8> {
    const FREE: u32 = 0xffff_ffff;
    const END: u32 = 0xffff_fffe;
    const FAT: u32 = 0xffff_fffd;
    const SECTOR_SIZE: usize = 512;

    let mut file = vec![0_u8; SECTOR_SIZE * 3];
    set_fields(
        &mut file,
        "d0 cf 11 e0 a1 b1 1a e1 @24 u16:0x003e u16:3 u16:0xfffe u16:9 u16:6 @44 u32:1 u32:0 \
             @56 u32:4096",
    );
    file[60..64].copy_from_slice(&END.to_le_bytes());
    file[68..72].copy_from_slice(&END.to_le_bytes());
    for index in 0..109 {
        let offset = 76 + index * 4;
        file[offset..offset + 4].copy_from_slice(&FREE.to_le_bytes());
    }
    file[76..80].copy_from_slice(&1_u32.to_le_bytes());

    let directory = &mut file[SECTOR_SIZE..SECTOR_SIZE * 2];
    for entry in directory.chunks_exact_mut(128) {
        entry[68..80].fill(0xff);
    }
    write_compound_directory_entry(directory, 0, "Root Entry", 5, 1);
    write_compound_directory_entry(directory, 1, name, 1, FREE);
    let fat = &mut file[SECTOR_SIZE * 2..SECTOR_SIZE * 3];
    fat.fill(0xff);
    fat[..4].copy_from_slice(&END.to_le_bytes());
    fat[4..8].copy_from_slice(&FAT.to_le_bytes());
    file
}

fn write_compound_directory_entry(
    directory: &mut [u8],
    index: usize,
    name: &str,
    object_type: u8,
    child: u32,
) {
    const NO_STREAM: u32 = 0xffff_ffff;
    let entry = &mut directory[index * 128..(index + 1) * 128];
    let name = name.encode_utf16().collect::<Vec<_>>();
    for (offset, unit) in name.iter().enumerate() {
        entry[offset * 2..offset * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    entry[64..66].copy_from_slice(&((u16::try_from(name.len()).unwrap() + 1) * 2).to_le_bytes());
    entry[66] = object_type;
    entry[67] = 1;
    entry[68..72].copy_from_slice(&NO_STREAM.to_le_bytes());
    entry[72..76].copy_from_slice(&NO_STREAM.to_le_bytes());
    entry[76..80].copy_from_slice(&child.to_le_bytes());
    entry[116..120].copy_from_slice(&NO_STREAM.to_le_bytes());
}

#[test]
fn detect_high_on_marker_after_header() {
    let f = synthetic_sldprt();
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&SldprtCodec, &f),
        Confidence::High
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(
            &SldprtCodec,
            b"\x00\x01\x02\x03 no marker here"
        ),
        Confidence::No
    );
}

#[test]
fn compound_detection_distinguishes_solidworks_and_generic_signals() {
    let file = synthetic_compound_with_storage("ISolidWorksInformation");
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&SldprtCodec, &file),
        Confidence::High
    );

    assert!(are_sldprt(&[
        "Contents",
        "Contents/Config-0",
        "Header2",
        "_MO_VERSION_7000",
        "_MO_VERSION_7000/History",
    ]));
    assert!(!are_sldprt(&["Header2", "_MO_VERSION_",]));
    assert!(!are_sldprt(&["Contents/Header2", "_MO_VERSION_7000",]));

    let generic_compound_document = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&SldprtCodec, &generic_compound_document),
        Confidence::No
    );
}

#[test]
fn scan_classifies_blocks_cells_and_directory() {
    let f = synthetic_sldprt();
    let scan = crate::test_support::container::scan(&f);
    assert_eq!(scan.version, Some(0x0000_0004));
    assert_eq!(scan.blocks.len(), 2);
    assert_eq!(scan.cache_cells.len(), 1);
    assert_eq!(scan.directory.len(), 1);

    let png = &scan.blocks[0];
    assert_eq!(png.section.name(), Some("PreviewPNG"));
    assert_eq!(png.family, container::PayloadFamily::PngPreview);

    let ps = &scan.blocks[1];
    assert_eq!(ps.section.name(), Some("Contents/Config-0-Partition"));
    assert_eq!(ps.family, container::PayloadFamily::Parasolid);

    assert_eq!(scan.cache_cells[0].name, "Contents/DisplayLists");
    assert_eq!(scan.cache_cells[0].logical_len, 900);
    assert_eq!(scan.directory[0].name, "[Content_Types].xml");
    assert_eq!(scan.directory[0].descriptor, [0; 14]);
}

#[test]
fn empty_block_name_is_anonymous_but_has_offset_owner() {
    assert_eq!(super::nibble_swap_name(&[]), Some(String::new()));

    let mut source = outer_header();
    source.extend(make_block(0x44, "", b"anonymous payload"));
    let scan = crate::test_support::container::scan(&source);
    let block = &scan.blocks[0];

    assert_eq!(block.section.name(), None);
    assert_eq!(block.section.source_stream().as_str(), "block@8");
}

#[test]
fn parasolid_partition_selection_withholds_ambiguous_sites() {
    let source = sldprt_with_colliding_sites();
    let scan = crate::test_support::container::scan(&source);

    assert!(container::has_parasolid_body_stream(&scan));
    assert!(container::select_active_parasolid_site(&scan).is_none());
}

#[test]
fn parasolid_partition_selection_passes_over_a_virtual_component_document() {
    let payload = parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body());
    let mut source = outer_header();
    source.extend(make_block(0x42, "VirtualComp/Box-sldprt", &payload));
    let scan = crate::test_support::container::scan(&source);

    assert!(container::select_active_parasolid_site(&scan).is_none());
}

#[test]
fn parasolid_partition_selection_retains_a_compound_stream_site() {
    let payload = parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body());
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("root");
    let stream = container::compound_stream(
        &ctx,
        "Contents/Config-0-Partition",
        7,
        11,
        payload,
        container::StreamPayload::Stored,
        &mut Vec::new(),
    )
    .expect("compound stream");
    let scan = container::completed_scan(
        &ctx,
        &[],
        None,
        NativeMarkers::default(),
        compound(vec![stream]),
    )
    .unwrap();

    let site = container::select_active_parasolid_site(&scan).expect("compound partition");
    assert_eq!(site.name(), "Contents/Config-0-Partition");
    assert_eq!(site.site_key(), "compound@7");
    assert!(matches!(site.section, container::Section::Compound(_)));
}

#[test]
fn parasolid_partition_selection_uses_explicit_active_source_index() {
    let mut source = sldprt_with_colliding_sites();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="First" SourceIndex="0"/><Configuration Name="Second" SourceIndex="1"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Second"/></swSolidWorks>"#,
    ));
    let scan = crate::test_support::container::scan(&source);

    let site = container::select_active_parasolid_site(&scan).expect("explicit active partition");
    assert_eq!(site.name(), "Contents/Config-1-Partition");
    assert!(site.header.description.contains("partition"));
}

#[test]
fn parasolid_partition_selection_uses_the_namespaced_manifest_active_id() {
    let mut source = sldprt_with_colliding_sites();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="First"/><Configuration Name="Second"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "Contents/Features",
        br#"<?xml version="1.0"?><swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swModel id="model-0" swConfigurationName="First" swConfigurationId="0"/><swModel id="model-1" swConfigurationName="Second" swConfigurationId="1"/><swConfigurationList><swConfiguration swName="First" swID="0" swModelRef="model-0" swMostRecentConfiguration="NO" swConfigurationNeedsUpdate="NO"/><swConfiguration swName="Second" swID="1" swModelRef="model-1" swMostRecentConfiguration="YES" swConfigurationNeedsUpdate="NO"/></swConfigurationList></swSolidWorks>"#,
    ));
    let scan = crate::test_support::container::scan(&source);

    assert_eq!(
        container::manifest_active_configuration(&scan),
        Some((1, Some("Second".to_string())))
    );
    assert_eq!(
        container::active_configuration_name_ref(&scan),
        Some("Second")
    );
    assert_eq!(container::active_configuration_index(&scan), Some(1));
    let site = container::select_active_parasolid_site(&scan).expect("manifest selects a site");
    assert_eq!(site.name(), "Contents/Config-1-Partition");
}

#[test]
fn parasolid_partition_selection_accepts_utf16_manifest_payloads() {
    let xml = r#"<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swModel id="second" swConfigurationName="Second" swConfigurationId="1"/><swConfigurationList><swConfiguration swID="1" swName="Second" swModelRef="second" swMostRecentConfiguration="YES" swConfigurationNeedsUpdate="NO"/></swConfigurationList></swSolidWorks>"#;
    let mut payload = vec![0xff, 0xfe];
    for unit in xml.encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    let mut source = sldprt_with_colliding_sites();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Second"/></Keywords>"#,
    ));
    source.extend(make_block(0x43, "Contents/Features", &payload));
    let scan = crate::test_support::container::scan(&source);

    assert_eq!(container::active_configuration_index(&scan), Some(1));
    let site = container::select_active_parasolid_site(&scan).expect("UTF-16 manifest");
    assert_eq!(site.name(), "Contents/Config-1-Partition");
}

#[test]
fn explicit_source_index_conflict_with_manifest_partition_is_unresolved() {
    let mut source = sldprt_with_colliding_sites();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="First"/><Configuration Name="Second" SourceIndex="0"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "Contents/Features",
        br#"<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swModel id="model-0" swConfigurationName="First" swConfigurationId="0"/><swModel id="model-1" swConfigurationName="Second" swConfigurationId="1"/><swConfigurationList><swConfiguration swName="Second" swID="1" swModelRef="model-1" swMostRecentConfiguration="YES" swConfigurationNeedsUpdate="NO"/></swConfigurationList></swSolidWorks>"#,
    ));
    let scan = crate::test_support::container::scan(&source);

    assert_eq!(container::active_configuration_index(&scan), None);
    assert!(container::active_configuration_name_ref(&scan).is_none());
    assert!(container::select_active_parasolid_site(&scan).is_none());
}

#[track_caller]
fn assert_no_manifest_activity(source: &[u8]) {
    let scan = crate::test_support::container::scan(source);
    assert_eq!(container::manifest_active_configuration(&scan), None);
    assert_eq!(container::active_configuration_index(&scan), None);
    assert!(container::select_active_parasolid_site(&scan).is_none());
}

#[test]
fn non_unique_manifest_activity_does_not_select_one_of_multiple_partitions() {
    for manifest in [
        br#"<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swConfigurationList><swConfiguration swID="0" swMostRecentConfiguration="NO"/><swConfiguration swID="1" swMostRecentConfiguration="NO"/></swConfigurationList></swSolidWorks>"#.as_slice(),
        br#"<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swConfigurationList><swConfiguration swID="0" swMostRecentConfiguration="YES"/><swConfiguration swID="1" swMostRecentConfiguration="YES"/></swConfigurationList></swSolidWorks>"#.as_slice(),
    ] {
        let mut source = sldprt_with_colliding_sites();
        source.extend(make_block(0x43, "Contents/Features", manifest));
        assert_no_manifest_activity(&source);
    }
}

#[test]
fn manifest_activity_is_read_only_from_the_features_stream() {
    let mut source = sldprt_with_colliding_sites();
    source.extend(make_block(
        0x42,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swConfigurationList><swConfiguration swID="1" swMostRecentConfiguration="YES"/></swConfigurationList></swSolidWorks>"#,
    ));
    assert_no_manifest_activity(&source);
}

const COMPLETE_CONFIGURATION_MANIFEST: &[u8] = br#"<swSolidWorks><swModel id="model" swConfigurationName="Second" swConfigurationId="1"/><swConfiguration swName="Second" swID="1" swModelRef="model" swMostRecentConfiguration="YES" swConfigurationNeedsUpdate="NO"/></swSolidWorks>"#;
const COMPLETE_CONFIGURATION_KEYWORDS: &[u8] =
    br#"<Keywords><Configuration Name="Second"/></Keywords>"#;

#[test]
fn modern_deflate_features_suffix_keeps_its_semantic_manifest_identity() {
    let mut source = sldprt_with_colliding_sites();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        COMPLETE_CONFIGURATION_KEYWORDS,
    ));
    source.extend(make_block(
        0x43,
        "Contents/Features__ZLB",
        COMPLETE_CONFIGURATION_MANIFEST,
    ));
    let scan = crate::test_support::container::scan(&source);
    assert_eq!(container::active_configuration_index(&scan), Some(1));
    assert_eq!(
        container::select_active_parasolid_site(&scan)
            .unwrap()
            .name(),
        "Contents/Config-1-Partition"
    );
}

#[test]
fn compound_features_suffix_requires_a_validated_wrapper_payload() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    for suffix in ["__ZLB", "__zlb"] {
        for validated in [false, true] {
            let features = container::compound_stream(
                &ctx,
                &format!("swXmlContents/Features{suffix}"),
                1,
                0,
                COMPLETE_CONFIGURATION_MANIFEST.to_vec(),
                if validated {
                    container::StreamPayload::Decoded {
                        bytes: COMPLETE_CONFIGURATION_MANIFEST.to_vec(),
                        count_mismatch: None,
                    }
                } else {
                    container::StreamPayload::Stored
                },
                &mut Vec::new(),
            )
            .unwrap();
            let keywords = container::compound_stream(
                &ctx,
                "swXmlswXmlContents/KeyWords",
                2,
                0,
                COMPLETE_CONFIGURATION_KEYWORDS.to_vec(),
                container::StreamPayload::Stored,
                &mut Vec::new(),
            )
            .unwrap();
            let scan = container::completed_scan(
                &ctx,
                &[],
                None,
                NativeMarkers::default(),
                compound(vec![features, keywords]),
            )
            .unwrap();
            assert_eq!(
                container::active_configuration_index(&scan),
                validated.then_some(1)
            );
            assert_eq!(
                container::active_configuration_name_ref(&scan),
                validated.then_some("Second")
            );
        }
    }
}

#[test]
fn unresolved_manifest_does_not_select_a_single_partition_as_active() {
    let mut source = outer_header();
    source.extend(make_block(
        0x41,
        "Contents/Config-0-Partition",
        &parasolid_with_body("partition", "SCH_SW_33103_11000", &triangle_body()),
    ));
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        COMPLETE_CONFIGURATION_KEYWORDS,
    ));
    let conflicting = String::from_utf8(COMPLETE_CONFIGURATION_MANIFEST.to_vec())
        .unwrap()
        .replace("swConfigurationId=\"1\"", "swConfigurationId=\"0\"");
    source.extend(make_block(
        0x43,
        "Contents/Features",
        conflicting.as_bytes(),
    ));
    let scan = crate::test_support::container::scan(&source);
    assert!(container::active_configuration_index(&scan).is_none());
    assert!(container::select_active_parasolid_site(&scan).is_none());
}

#[test]
fn parasolid_partition_selection_never_uses_a_deltas_section() {
    let mut source = outer_header();
    source.extend(make_block(
        0x21,
        "Contents/Config-0-Deltas",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body()),
    ));
    let scan = crate::test_support::container::scan(&source);

    assert!(container::has_parasolid_body_stream(&scan));
    assert!(container::select_active_parasolid_site(&scan).is_none());
}

#[test]
fn inspect_enumerates_every_structure() {
    let f = synthetic_sldprt();
    let mut cur = Cursor::new(f);
    let summary = SldprtCodec
        .inspect(&mut cur, &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.format(), "sldprt");
    assert_eq!(summary.container_kind, "sldprt-blocks");
    assert_eq!(
        summary
            .entries
            .iter()
            .filter(|e| e.role == ContainerRole::Block)
            .count(),
        2
    );
    assert!(summary
        .entries
        .iter()
        .any(|e| e.role == ContainerRole::CacheCell));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.role == ContainerRole::DirectoryEntry));
    assert!(summary
        .notes
        .iter()
        .any(|n| n.contains("active Parasolid B-rep candidate")));
}

#[test]
fn oversized_block_candidate_is_skipped_without_fusing_the_session() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut source = outer_header();
    let mut block = make_block(0x20, "PreviewPNG", b"png");
    let declared = u32::try_from(ctx.per_expand_allowance()).unwrap() + 1;
    block[super::block_hdr::UNCOMP_SZ..super::block_hdr::UNCOMP_SZ + 4]
        .copy_from_slice(&declared.to_le_bytes());
    source.extend(block);
    source.extend(make_block(0x21, "Kept", b"kept payload"));
    let scan = container::scan(&ctx, cadmpeg_core::decode::View::over_retained(&source)).unwrap();
    assert_eq!(scan.blocks.len(), 1);
    assert_eq!(scan.blocks[0].type_id, 0x21);
    assert!(ctx.finish_session().is_ok());
}

#[test]
fn directory_block_follows_policy_per_expand_limit_and_reports_limit() {
    let mut raw = outer_header();
    raw.extend(make_block(0x20, "Small", b"small payload"));
    let payload = vec![b'x'; 20_000];
    raw.extend(make_block(0x21, "Large", &payload));
    let source = crate::test_support::container::native_envelope_fixture(&raw);

    let arena = DecodeArena::new();
    let mut tight = DecodePolicy::service();
    tight.limits.max_decompressed_bytes_per_expand = 16 * 1024;
    let (ctx, root) = DecodeContext::from_root_bytes(&source, &arena, &tight).unwrap();
    let Err(CodecError::ResourceLimit(limit)) = container::scan(&ctx, root) else {
        panic!("directory-referenced oversized block must report ResourceLimit");
    };
    assert_eq!(limit.dimension, ResourceDimension::DecompressedBytes);
    assert_eq!(limit.limit, 16 * 1024);
    assert_eq!(limit.additional, u64_from_index(payload.len()));

    let mut roomy = DecodePolicy::service();
    roomy.limits.max_decompressed_bytes_per_expand = 64 * 1024;
    let (ctx, root) = DecodeContext::from_root_bytes(&source, &arena, &roomy).unwrap();
    let scan = container::scan(&ctx, root).expect("raised policy limit admits the block");
    assert_eq!(scan.blocks.len(), 2);
    assert_eq!(scan.blocks[1].payload, payload);
}

#[test]
fn directory_block_over_512_mib_reports_limit_or_follows_desktop_allowance() {
    use cadmpeg_core::decode::View;
    let declared = 650_u32 * 1024 * 1024;
    let mut raw = outer_header();
    raw.extend(make_block(0x20, "Small", b"small payload"));
    raw.extend(make_block(0x21, "Huge", b"stub"));
    let mut source = crate::test_support::container::native_envelope_fixture(&raw);
    let initial = crate::test_support::container::scan(&source);
    assert_eq!(initial.blocks.len(), 2);
    let local_at = initial.blocks[1].offset + super::block_hdr::UNCOMP_SZ;
    let central_at = initial.directory[1].offset + super::block_hdr::UNCOMP_SZ;
    source[local_at..local_at + 4].copy_from_slice(&declared.to_le_bytes());
    source[central_at..central_at + 4].copy_from_slice(&declared.to_le_bytes());

    let arena = DecodeArena::new();
    let (service_ctx, root) =
        DecodeContext::from_root_bytes(&source, &arena, &DecodePolicy::service()).unwrap();
    let Err(CodecError::ResourceLimit(limit)) = container::scan(&service_ctx, root) else {
        panic!("service policy must report ResourceLimit for 650 MiB directory block");
    };
    assert_eq!(limit.dimension, ResourceDimension::DecompressedBytes);
    assert_eq!(limit.limit, service_ctx.per_expand_allowance());
    assert_eq!(limit.additional, u64::from(declared));

    let (desktop_ctx, root) =
        DecodeContext::from_root_bytes(&source, &arena, &DecodePolicy::desktop()).unwrap();
    desktop_ctx
        .charge_input(8 * 1024 * 1024, "test input allowance")
        .unwrap();
    assert!(desktop_ctx.per_expand_allowance() > u64::from(declared));
    assert_eq!(View::u32_le_at(&source, local_at), Some(declared));
    let scan = container::scan(&desktop_ctx, root)
        .expect("desktop allowance admits the frame to inflation validation");
    assert_eq!(scan.blocks.len(), 1);
    assert_eq!(scan.given_up.len(), 1);

    let mut single_raw = outer_header();
    single_raw.extend(make_block(0x22, "OnlyHuge", b"stub"));
    let mut single = crate::test_support::container::native_envelope_fixture(&single_raw);
    let single_initial = crate::test_support::container::scan(&single);
    let local_at = single_initial.blocks[0].offset + super::block_hdr::UNCOMP_SZ;
    let central_at = single_initial.directory[0].offset + super::block_hdr::UNCOMP_SZ;
    single[local_at..local_at + 4].copy_from_slice(&declared.to_le_bytes());
    single[central_at..central_at + 4].copy_from_slice(&declared.to_le_bytes());
    let (single_ctx, single_root) =
        DecodeContext::from_root_bytes(&single, &arena, &DecodePolicy::service()).unwrap();
    let Err(CodecError::ResourceLimit(limit)) = container::scan(&single_ctx, single_root) else {
        panic!("single-block oversized directory must report ResourceLimit");
    };
    assert_eq!(limit.dimension, ResourceDimension::DecompressedBytes);
    assert_eq!(limit.limit, single_ctx.per_expand_allowance());
    assert_eq!(limit.additional, u64::from(declared));
}

#[test]
fn history_zlb_stream_that_does_not_inflate_is_unread() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let keywords = container::compound_stream(
        &ctx,
        "swXmlContents/KeyWords__ZLB",
        1,
        0,
        b"\x00\x01 not a deflate stream".to_vec(),
        container::StreamPayload::Stored,
        &mut Vec::new(),
    )
    .unwrap();
    let scan = container::completed_scan(
        &ctx,
        &[],
        None,
        container::NativeMarkers::default(),
        container::CompoundStreams {
            streams: vec![keywords],
            ..container::CompoundStreams::default()
        },
    )
    .unwrap();
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let histories =
        crate::history::histories(&ctx, &scan, &mut annotations, &mut losses, &mut given_up)
            .unwrap();
    assert!(histories.is_empty());
    assert!(losses.is_empty());
    let unread = given_up
        .iter()
        .map(cadmpeg_ir::unknown::part::GivenUpPart::loss)
        .collect::<Vec<_>>();
    assert_eq!(unread.len(), 1);
    assert_eq!(
        unread[0].code,
        cadmpeg_ir::unknown::part::record_unreadable_kind()
    );
    assert!(
        unread[0]
            .message
            .contains("no XML payload is decoded from it"),
        "{}",
        unread[0].message
    );
}

#[test]
fn compound_scan_preserves_malformed_open_error() {
    let error = container::scan(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_core::decode::View::over_retained(&COMPOUND_FILE_MAGIC),
    )
    .err()
    .unwrap();
    assert!(matches!(error, CodecError::Malformed(_)));
}

#[test]
fn xml_text_skips_either_lead_marker() {
    for marker in [0x85, 0x86] {
        let mut payload = vec![marker];
        payload.extend_from_slice(b"<?xml version=\"1.0\"?><Keywords/>");
        assert_eq!(
            container::xml_text(&payload).as_deref(),
            Some("<?xml version=\"1.0\"?><Keywords/>")
        );
    }
    assert_eq!(container::xml_text(&[0x84, b'<', b'a', b'/', b'>']), None);
}

#[test]
fn lead_byte_85_is_xml_only_before_a_declaration() {
    assert_eq!(
        container::payload_family(b"\x85<?xml version=\"1.0\"?><Keywords/>"),
        container::PayloadFamily::Xml
    );
    assert_eq!(
        container::payload_family(b"\x85\x00\x01<\x02\x03"),
        container::PayloadFamily::Unknown
    );
}

#[test]
fn xml_utf16_replacement_decodes_unpaired_surrogate() {
    let decoded = container::xml_text_checked(&[0xff, 0xfe, 0, 0xd8, 0x5a]).unwrap();
    assert_eq!(decoded.text.as_ref(), "\u{FFFD}");
    assert!(decoded.utf16_damaged);
    let odd = container::xml_text_checked(&[0xff, 0xfe, b'<', 0, 0x5a]).unwrap();
    assert_eq!(odd.text.as_ref(), "<");
    assert!(odd.utf16_damaged);
    let clean = container::xml_text_checked(&[0xff, 0xfe, b'<', 0]).unwrap();
    assert_eq!(clean.text.as_ref(), "<");
    assert!(!clean.utf16_damaged);
}

#[test]
fn compound_parasolid_wrapper_expands_once() {
    use std::io::Write as _;
    let mut payload = parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body());
    payload.resize(8192, 0xff);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&payload).unwrap();
    let member = encoder.finish().unwrap();
    let mut wrapper = crate::parasolid::WRAPPED_PAYLOAD_MAGIC.to_vec();
    wrapper.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
    wrapper.extend_from_slice(&u32::try_from(member.len()).unwrap().to_le_bytes());
    wrapper.extend_from_slice(&member);
    wrapper.extend_from_slice(&[0; 8]);
    assert!(wrapper.len() <= 4096);
    wrapper.resize(4096, 0);
    let mut source = cadmpeg_test_support::compound::compound_fixture();
    source[1024..5120].copy_from_slice(&wrapper);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_total = u64_from_index(payload.len());
    let (ctx, root) = DecodeContext::from_root_bytes(&source, &arena, &policy).unwrap();
    let scan = super::scan(&ctx, root).expect("one expansion fits the allowance");
    let [stream] = scan.compound_streams.as_slice() else {
        panic!("one CFB stream");
    };
    assert_eq!(stream.payload, wrapper);
    assert_eq!(stream.decoded_payload.as_deref(), Some(payload.as_slice()));
    let [parasolid] = stream.ps_streams.as_slice() else {
        panic!("one Parasolid stream");
    };
    assert_eq!(parasolid.payload, payload);
    assert_eq!(parasolid.offset, 0);
    assert_eq!(parasolid.header.description, "partition body");
    ctx.finish_session().unwrap();
}

/// A compound file whose one stream is a ZLB wrapper around `parts`, one frame
/// each, with `tail` after them.
fn wrapped_compound(parts: &[&[u8]], tail: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut wrapper = crate::parasolid::WRAPPED_PAYLOAD_MAGIC.to_vec();
    for part in parts {
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(part).unwrap();
        let member = encoder.finish().unwrap();
        wrapper.extend_from_slice(&u32::try_from(part.len()).unwrap().to_le_bytes());
        wrapper.extend_from_slice(&u32::try_from(member.len()).unwrap().to_le_bytes());
        wrapper.extend_from_slice(&member);
    }
    wrapper.extend_from_slice(tail);
    assert!(wrapper.len() <= 4096);
    wrapper.resize(4096, 0);
    let mut source = cadmpeg_test_support::compound::compound_fixture();
    source[1024..5120].copy_from_slice(&wrapper);
    source
}

fn only_decoded_stream(source: &[u8]) -> Option<Vec<u8>> {
    let mut scan = crate::test_support::container::scan(source);
    assert_eq!(scan.compound_streams.len(), 1);
    scan.compound_streams.remove(0).decoded_payload
}

#[test]
fn a_wrapped_compound_stream_joins_its_frames_in_order() {
    let source = wrapped_compound(&[b"<tree><a/>", b"<b/>", b"</tree>"], &[0; 8]);
    assert_eq!(
        only_decoded_stream(&source).as_deref(),
        Some(b"<tree><a/><b/></tree>".as_slice())
    );
}

#[test]
fn a_wrapped_compound_stream_with_an_unreadable_later_frame_is_not_read_in_part() {
    let partition = parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body());
    let source = wrapped_compound(&[&partition], &[0; 8]);
    let whole = crate::test_support::container::scan(&source);
    assert_eq!(whole.compound_streams[0].ps_streams.len(), 1);
    // A second frame that declares four bytes and holds no zlib member.
    let mut broken = Vec::new();
    broken.extend_from_slice(&4_u32.to_le_bytes());
    broken.extend_from_slice(&4_u32.to_le_bytes());
    broken.extend_from_slice(&[0xff; 4]);
    // One that runs past the stream.
    let past = [4_u32.to_le_bytes(), 9_000_u32.to_le_bytes()].concat();
    for tail in [broken, past] {
        let source = wrapped_compound(&[&partition], &tail);
        let scan = crate::test_support::container::scan(&source);
        let [stream] = scan.compound_streams.as_slice() else {
            panic!("one CFB stream");
        };
        assert_eq!(stream.decoded_payload, None);
        assert!(stream.ps_streams.is_empty());
        let [given_up] = scan.given_up.as_slice() else {
            panic!("the wrapper is given up once");
        };
        assert_eq!(given_up.kind(), super::WRAPPED_MEMBER_PART);
        assert_eq!(given_up.stream(), Some(&stream.path));
    }
}

#[test]
fn specified_empty_native_block_remains_a_named_semantic_section() {
    let mut source = outer_header();
    let block = make_block(0x42, "Contents/Empty", &[]);
    assert_eq!(&block[block.len() - 2..], &[0x03, 0x00]);
    source.extend(block);
    let scan = crate::test_support::container::scan(&source);
    assert_eq!(scan.blocks.len(), 1);
    assert_eq!(scan.blocks[0].comp_sz, 2);
    assert!(scan.blocks[0].payload.is_empty());
    let sections: Vec<_> = scan.sections().collect();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].name(), Some("Contents/Empty"));
    assert!(sections[0].payload().is_empty());
}

#[test]
fn empty_native_block_still_requires_compressed_member_and_valid_crc() {
    let mut block = make_block(0x42, "Contents/Empty", &[]);
    block[super::block_hdr::CRC32..super::block_hdr::CRC32 + 4]
        .copy_from_slice(&1_u32.to_le_bytes());
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let read = super::try_block(
        &ctx,
        cadmpeg_core::decode::View::over_retained(&block),
        0,
        &mut Vec::new(),
    );
    assert!(matches!(read, Ok(super::LocalFrame::Mismatched(_))));
    block[super::block_hdr::CRC32..super::block_hdr::CRC32 + 4]
        .copy_from_slice(&0_u32.to_le_bytes());
    block[super::block_hdr::COMP_SZ..super::block_hdr::COMP_SZ + 4]
        .copy_from_slice(&0_u32.to_le_bytes());
    let read = super::try_block(
        &ctx,
        cadmpeg_core::decode::View::over_retained(&block),
        0,
        &mut Vec::new(),
    );
    assert!(matches!(read, Ok(super::LocalFrame::Unread)));
}

#[test]
fn truncated_native_outer_header_refuses_before_semantic_scan() {
    let header = outer_header();
    for len in 0..super::outer_hdr::LEN {
        let source = &header[..len];
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(source, &arena, &DecodePolicy::service()).unwrap();
        let Err(CodecError::Truncated {
            location,
            operation,
        }) = container::scan(&ctx, root)
        else {
            panic!("expected a truncated outer header at length {len}");
        };
        assert_eq!(location.space, root.location().space);
        assert_eq!(location.offset, u64_from_index(root.start()));
        assert_eq!(operation, "read SLDPRT native outer header");
        assert!(matches!(
            SldprtCodec.decode(
                &mut Cursor::new(source),
                &cadmpeg_ir::codec::DecodeOptions::default()
            ),
            Err(cadmpeg_ir::codec::DecodeFailure::Codec(
                CodecError::Truncated { .. }
            ))
        ));
    }
}

mod weldment;

mod auxiliary_refusal;
#[test]
fn embedded_document_sections_are_the_imported_folder_and_document_extensions() {
    use super::is_embedded_document;
    assert!(is_embedded_document("ImportedComp/Pin"));
    assert!(is_embedded_document("importedcomp/part1"));
    assert!(is_embedded_document("ImportedComp\\part1"));
    assert!(is_embedded_document("Box.SLDASM"));
    assert!(is_embedded_document("folder/pin.sldprt"));
    assert!(!is_embedded_document("Contents/Config-0"));
    assert!(!is_embedded_document("prt"));
    assert!(is_embedded_document("Box.SLDASM__ZLB"));
    assert!(is_embedded_document("folder/pin.sldprt__zlb"));
    assert!(!is_embedded_document("Contents/Config-0__ZLB"));
}

#[test]
fn a_virtual_component_section_key_is_its_name_after_the_folder() {
    use super::virtual_component_key;
    assert_eq!(
        virtual_component_key("VirtualComp/Part9-sldprt").as_deref(),
        Some("part9-sldprt")
    );
    assert_eq!(
        virtual_component_key("virtualcomp/Pivot Chain-SLDPRT__ZLB").as_deref(),
        Some("pivot chain-sldprt")
    );
    assert_eq!(
        virtual_component_key("VirtualComp\\Part9-sldprt").as_deref(),
        Some("part9-sldprt")
    );
    assert_eq!(virtual_component_key("VirtualComp/-sldprt"), None);
    assert_eq!(virtual_component_key("VirtualComp/Part9"), None);
    assert_eq!(virtual_component_key("ImportedComp/Pin.sldprt"), None);
}

#[test]
fn a_component_body_section_states_its_configuration_and_stamp() {
    use super::{component_body_key, component_body_section, is_partition_section};
    let name = "Config-3_caBodyPartition_00000000000000af";
    let key = component_body_key(name).expect("a component body name");
    assert_eq!(key.configuration, 3);
    for section in [
        "Attachments/Config-3_caBodyPartition_00000000000000af",
        "attachments\\config-3_CABODYPARTITION_00000000000000AF",
        "Attachments/Config-3_caBodyPartition_00000000000000af__ZLB",
    ] {
        assert_eq!(component_body_section(section), Some(key));
        assert!(!is_partition_section(section));
    }
    for section in [
        name,
        "Contents/Config-3_caBodyPartition_00000000000000af",
        "Attachments/Config-_caBodyPartition_00000000000000af",
        "Attachments/Config-3_caBodyPartition_af",
        "Attachments/Config-3_caBodyPartition_+0000000000000af",
        "Attachments/Config-3-Partition",
    ] {
        assert_eq!(component_body_section(section), None);
    }
}

#[test]
fn stock_body_section_role_requires_a_configuration_suffix() {
    for name in [
        "Contents/Config-0-StockBodies",
        "Contents\\Config-17-StockBodies",
        "contents/config-2-stockbodies",
    ] {
        assert!(container::is_stock_bodies_section(name));
    }
    for name in [
        "Contents/Config-0-Partition",
        "Contents/Config-0-StockBodiesExtra",
        "Contents/Config--StockBodies",
        "Contents/Config-a-StockBodies",
        "Contents/StockBodies",
    ] {
        assert!(!container::is_stock_bodies_section(name));
    }
}

#[test]
fn configuration_body_section_requires_a_configuration_index() {
    for name in [
        "Contents/Config-0-Body",
        "Contents\\Config-12-Body",
        "contents/config-3-body",
    ] {
        assert!(container::is_configuration_body_section(name));
    }
    for name in [
        "Contents/Config-0-Partition",
        "Contents/Config-0-FeatureBodies",
        "Contents/Config-0-StockBodies",
        "Contents/Config--Body",
        "Contents/Config-a-Body",
        "Contents/Body",
    ] {
        assert!(!container::is_configuration_body_section(name));
    }
}

#[test]
fn stock_body_partition_does_not_compete_for_active_geometry() {
    let payload = parasolid_with_body(
        ": TRANSMIT FILE (partition) created by modeller version 2400000",
        "SCH_2400000_20000_13006",
        &triangle_body(),
    );
    let mut source = outer_header();
    source.extend(make_block(0x20, "Contents/Config-0-StockBodies", &payload));
    let scan = crate::test_support::container::scan(&source);
    assert!(container::select_active_parasolid_site(&scan).is_none());
    source.extend(make_block(0x20, "Contents/Config-0-Partition", &payload));
    let scan = crate::test_support::container::scan(&source);
    let site = container::select_active_parasolid_site(&scan).unwrap();
    assert_eq!(site.name(), "Contents/Config-0-Partition");
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let streams = [
        "Contents/Config-0-StockBodies",
        "Contents/Config-0-Partition",
    ]
    .into_iter()
    .enumerate()
    .map(|(index, name)| {
        container::compound_stream(
            &ctx,
            name,
            u32::try_from(index).unwrap(),
            11,
            payload.clone(),
            container::StreamPayload::Stored,
            &mut Vec::new(),
        )
        .unwrap()
    })
    .collect();
    let scan =
        container::completed_scan(&ctx, &[], None, NativeMarkers::default(), compound(streams))
            .unwrap();
    let site = container::select_active_parasolid_site(&scan).unwrap();
    assert_eq!(site.name(), "Contents/Config-0-Partition");
}

#[test]
fn the_retained_envelope_parses_under_the_session_ceilings() {
    let envelope = br#"<?xml version="1.0"?><swSolidWorks swVersion="34000"/>"#.as_slice();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_total = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let Err(CodecError::ResourceLimit(limit)) =
        container::first_solidworks_envelope(&ctx, [envelope])
    else {
        panic!("the ceiling refuses the envelope tree");
    };
    assert_eq!(limit.operation, "SLDPRT retained envelope XML tree");
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let read = container::first_solidworks_envelope(&ctx, [envelope]).unwrap();
    assert_eq!(
        read.and_then(|envelope| envelope.sw_version).as_deref(),
        Some("34000")
    );
}

#[test]
fn a_compound_file_states_no_outer_version_word() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let source = cadmpeg_test_support::compound::compound_fixture();
    assert_eq!(crate::test_support::container::scan(&source).version, None);
    let result = crate::SldprtCodec
        .decode(&mut std::io::Cursor::new(source), &DecodeOptions::default())
        .expect("decode");
    let attributes = &result.ir().source.as_ref().expect("source").attributes;
    assert!(!attributes.keys().any(|key| key.as_str() == "outer_version"));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.starts_with("the outer version word")));
}

#[test]
fn scrub_property_container_preserves_other_bytes() {
    let mut source = crate::test_support::container::scrub_property_fixture(65001, b"Example\0");
    let (output, report) = crate::scrub::scrub(&source).unwrap();
    assert!(!report.clean);
    assert_eq!(report.changed.len(), 1);
    assert!(!report.unchecked.is_empty());
    assert_eq!(&output[1112..1120], b"       \0");
    source[1112..1120].copy_from_slice(b"       \0");
    assert_eq!(output, source);
    let (again, report) = crate::scrub::scrub(&output).unwrap();
    assert_eq!(again, output);
    assert!(report.changed.is_empty());
}

#[test]
fn scrub_codepage_1200_lpstr_clears_every_code_unit() {
    let text: Vec<u8> = "Example\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut source = crate::test_support::container::scrub_property_fixture(1200, &text);
    let (output, report) = crate::scrub::scrub(&source).unwrap();
    assert_eq!(report.changed.len(), 1);
    let expected: Vec<u8> = "       \0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(&output[1112..1128], expected);
    source[1112..1128].copy_from_slice(&expected);
    assert_eq!(output, source);
}

#[test]
fn walk_version_prefers_the_declaration_then_the_offset_then_the_storage_name() {
    assert_eq!(
        super::stated_walk_version(Some("15000"), &[], Some("10000")),
        Some(15_000)
    );
    let mut config = vec![0; 26];
    config[22..26].copy_from_slice(&12_000_u32.to_le_bytes());
    assert_eq!(
        super::stated_walk_version(None, &config, Some("10000")),
        Some(12_000)
    );
    config[22..26].copy_from_slice(&5_000_u32.to_le_bytes());
    assert_eq!(
        super::stated_walk_version(None, &config, Some("10000")),
        Some(10_000)
    );
    assert_eq!(super::stated_walk_version(None, &config, None), None);
    assert_eq!(
        super::stated_walk_version(Some("not a version"), &config, None),
        None
    );
}

#[test]
fn zero_sw_version_is_absent_in_part_and_walk_version() {
    let mut source = crate::test_support::container::outer_header();
    source.extend(crate::test_support::container::make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<?xml version="1.0"?><swSolidWorks swVersion="0"/>"#,
    ));
    let scan = crate::test_support::container::scan(&source);
    assert_eq!(crate::dialect::part_version(&scan), None);

    let mut config = vec![0u8; 26];
    config[22..26].copy_from_slice(&14_000u32.to_le_bytes());
    assert_eq!(
        super::stated_walk_version(Some("0"), &config, Some("13000")),
        Some(14_000)
    );
    assert_eq!(
        super::stated_walk_version(Some("0"), &[], Some("13000")),
        Some(13_000)
    );
}

#[test]
fn parse_and_part_version_cover_whitespace_zero_and_storage_fallback() {
    assert_eq!(container::parse_sw_version(""), None);
    assert_eq!(container::parse_sw_version("0"), None);
    assert_eq!(container::parse_sw_version(" 0 "), None);
    assert_eq!(container::parse_sw_version("SW2019"), None);
    assert_eq!(container::parse_sw_version(" \t15000\r\n"), Some(15_000));

    let mut storage_only = crate::test_support::container::outer_header();
    storage_only.extend(crate::test_support::container::make_block(
        0x44,
        "_MO_VERSION_14000/Biography",
        &[0; 4],
    ));
    assert_eq!(
        crate::dialect::part_version(&crate::test_support::container::scan(&storage_only)),
        Some(14_000)
    );

    let mut invalid_over_storage = storage_only;
    invalid_over_storage.extend(crate::test_support::container::make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<?xml version="1.0"?><swSolidWorks swVersion="0"/>"#,
    ));
    assert_eq!(
        crate::dialect::part_version(&crate::test_support::container::scan(&invalid_over_storage)),
        None
    );
}

#[test]
fn scrub_invalid_codepage_control_leaves_set_unchecked() {
    for (offset, replacement) in [
        (56, 9_u32.to_le_bytes()),
        (64, 1_u32.to_le_bytes()),
        (72, 3_u32.to_le_bytes()),
        (76, 65000_u32.to_le_bytes()),
    ] {
        let mut source =
            crate::test_support::container::scrub_property_fixture(65001, b"Example\0");
        source[1024 + offset..1024 + offset + replacement.len()].copy_from_slice(&replacement);
        let (output, report) = crate::scrub::scrub(&source).unwrap();
        assert_eq!(output, source);
        assert!(report.changed.is_empty());
        assert!(report
            .unchecked
            .iter()
            .any(|field| field.ends_with(": malformed property set")));
    }
}

#[test]
fn scrub_reads_a_code_page_whose_type_padding_is_not_zero() {
    let mut source = crate::test_support::container::scrub_property_fixture(65001, b"Example\0");
    source[1096..1100].copy_from_slice(&0x0001_0002_u32.to_le_bytes());
    let (_, report) = crate::scrub::scrub(&source).unwrap();
    assert!(!report.changed.is_empty());
}

#[test]
fn the_bodies_of_a_component_that_the_assembly_cuts_have_a_section_name() {
    for name in [
        "Attachments/Config-0_caBodyPartition_000000015B8ED660",
        "Attachments\\Config-12_caBodyPartition_00000009C7D40CC0",
        "ATTACHMENTS/CONFIG-0_CABODYPARTITION_000000015B8ED660",
    ] {
        assert!(container::is_cut_component_section(name), "{name}");
    }
    for name in ["Contents/Config-0-Partition", "Attachments/caBodyPartition"] {
        assert!(!container::is_cut_component_section(name), "{name}");
    }
}

#[test]
fn a_truncated_wrapped_compound_header_is_given_up() {
    let mut wrapper = crate::parasolid::WRAPPED_PAYLOAD_MAGIC.to_vec();
    wrapper.extend_from_slice(&[0x04, 0x00, 0x00, 0x00]);
    let mut source = cadmpeg_test_support::compound::compound_fixture();
    source[1024..1024 + wrapper.len()].copy_from_slice(&wrapper);
    source[1024 + wrapper.len()..5120].fill(0);
    let scan = crate::test_support::container::scan(&source);
    let [stream] = scan.compound_streams.as_slice() else {
        panic!("one CFB stream");
    };
    assert_eq!(stream.decoded_payload, None);
    let [given_up] = scan.given_up.as_slice() else {
        panic!("the truncated wrapper is given up once");
    };
    assert_eq!(given_up.kind(), super::WRAPPED_MEMBER_PART);
    assert_eq!(given_up.stream(), Some(&stream.path));
}

#[test]
fn backslash_paths_match_sldprt_and_features_manifest_classifiers() {
    assert!(super::is_features_manifest_name(Some(r"Contents\Features")));
    assert!(super::is_features_manifest_name(Some(
        r"Contents\Features__ZLB"
    )));
    assert!(compound_paths_are_sldprt(|test| {
        ["Header2", r"Contents\Config-0-ResolvedFeatures"]
            .into_iter()
            .any(test)
    }));
}

#[test]
fn decode_wrapped_payload_rejects_truncated_zero_and_trailing_bytes() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut truncated_zero = crate::parasolid::WRAPPED_PAYLOAD_MAGIC.to_vec();
    truncated_zero.extend_from_slice(&[0; 4]);
    let view = cadmpeg_core::decode::View::over_retained(&truncated_zero);
    assert!(matches!(
        super::decode_wrapped_payload(&ctx, view).unwrap(),
        super::StreamPayload::Unreadable(range) if range == (0..truncated_zero.len())
    ));
}
