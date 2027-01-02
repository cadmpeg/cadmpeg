// SPDX-License-Identifier: Apache-2.0

use crate::container::{self, ExpandedSection};
use crate::test_support::build_prt;
use crate::CreoCodec;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, InspectOptions, LimitScope};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions};
use std::io::Cursor;

#[test]
fn non_ascii_section_name_release_and_schema_do_not_abort() {
    let mut bytes = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n".to_vec();
    bytes.extend_from_slice(b"\n#bad\xffname\nignored\n");
    bytes.extend_from_slice(b"#BasicData\n\xe0\x0amodel_name\0\xf1PART_OK\0");
    let scan = container::scan_bytes_ok(bytes);
    assert_eq!(
        scan.framing
            .model_name
            .as_ref()
            .map(|name| name.name.as_str()),
        Some("PART_OK")
    );

    let legacy_non_ascii_release =
        b"#UGC:1 PART 1 0\nNULL\n#P_OBJECT 6\n#END_OF_P_OBJECT\n#Pro/ENGINEER Release 11.\xff\n#END_OF_UGC\n";
    let scan = container::scan_bytes_ok(legacy_non_ascii_release.as_slice());
    let legacy = scan
        .framing
        .layout
        .legacy_ascii()
        .expect("valid legacy frame");
    assert_eq!(legacy.schema, "6");
    assert_eq!(legacy.product_release, None);

    let legacy_non_ascii_schema =
        b"#UGC:1 PART 1 0\nNULL\n#P_OBJECT 6\xff\n#END_OF_P_OBJECT\n#Pro/ENGINEER Release 11.0\n#END_OF_UGC\n";
    let scan = container::scan_bytes_ok(legacy_non_ascii_schema.as_slice());
    assert!(scan.framing.layout.legacy_ascii().is_none());
}

#[test]
fn damaged_visibgeom_census_and_parent_feats_survive_inspect_and_decode() {
    let data = build_prt(
        "test",
        &[
            ("BasicData", b"\xe0\x0amodel_name\0\xf1SURVIVED\0".to_vec()),
            (
                "VisibGeom",
                b"srf_array\0\xf8\x81parent_feats\0\xf8\x01\x81".to_vec(),
            ),
        ],
    );
    let summary = CreoCodec
        .inspect(&mut Cursor::new(&data), &InspectOptions::default())
        .expect("inspect should survive corrupt VisibGeom census/parent_feats");
    assert!(!summary.losses.is_empty());

    let decoded = CreoCodec
        .decode(&mut Cursor::new(&data), &DecodeOptions::default())
        .expect("decode should survive corrupt VisibGeom census/parent_feats");
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .and_then(|source| source.attributes.get("model_name"))
            .map(String::as_str),
        Some("SURVIVED")
    );
    assert!(!decoded.report().losses.is_empty());
}

#[test]
fn duplicate_solid_primdata_is_isolated_in_scan_bytes() {
    let section = |source_offset| ExpandedSection {
        name: "SolidPrimdata".to_owned(),
        source_offset,
        compressed_length: 0,
        data: Vec::new(),
    };
    let mut losses = Vec::new();
    let mut failures = Vec::new();
    crate::decode::with_service_context(|ctx| {
        container::scan_primitives_isolated(
            ctx,
            &[section(1), section(2)],
            &mut losses,
            &mut failures,
        )
        .expect("duplicate SolidPrimdata should be isolated");
        assert!(ctx.resource_refusal().is_none());
    });
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].kind, "section-primitives");
    assert_eq!(losses.len(), 1);
}

#[test]
fn part_limit_in_compressed_section_does_not_fuse_session_and_session_limit_propagates() {
    let header = b"#UGC:2 PART test\n#-END_OF_UGC_HEADER\n";
    let basic_section = b"#BasicData\n\xe0\x0amodel_name\0\xf1KEPT\0";
    let compressed_payload = [
        0x1f, 0x9d, 0x90, 0x54, 0x9e, 0x08, 0x29, 0xf2, 0x44, 0x8a, 0x93, 0x27, 0x54, 0x02, 0x0e,
        0x2c, 0xa8, 0x90, 0xa0, 0x41, 0x84, 0x0a, 0x00,
    ];
    let mut large_section = b"#LargeText\n".to_vec();
    large_section.extend_from_slice(&compressed_payload);
    let toc_header = "#UGC_TOC 2 2 48\n";
    let toc_end = "#END_OF_TOC_HEADER\n";
    let basic_rel = toc_header.len() + 2 * 48 + toc_end.len();
    let large_rel = basic_rel + basic_section.len();
    let row_basic = format!(
        "{:<47}\n",
        format!("BasicData {:x} {:x} 0", basic_rel, basic_section.len())
    );
    let row_large = format!(
        "{:<47}\n",
        format!("LargeText {:x} {:x} 19", large_rel, large_section.len())
    );
    assert_eq!(row_basic.len(), 48);
    assert_eq!(row_large.len(), 48);

    let mut data = header.to_vec();
    data.extend_from_slice(toc_header.as_bytes());
    data.extend_from_slice(row_basic.as_bytes());
    data.extend_from_slice(row_large.as_bytes());
    data.extend_from_slice(toc_end.as_bytes());
    data.extend_from_slice(basic_section);
    data.extend_from_slice(&large_section);

    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 8;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&data, &arena, &policy).expect("context");
    let scan = container::scan_bytes(&ctx, data.as_slice())
        .expect("part-scoped expansion refusal must not abort scan");
    assert!(ctx.resource_refusal().is_none());
    assert_eq!(scan.framing.expansion_losses.len(), 1);
    assert_eq!(
        scan.framing
            .model_name
            .as_ref()
            .map(|name| name.name.as_str()),
        Some("KEPT")
    );

    let mut session_policy = DecodePolicy::service();
    session_policy.limits.max_entities = 0;
    let error = CreoCodec
        .decode(
            &mut Cursor::new(&data),
            &DecodeOptions {
                policy: session_policy,
                ..DecodeOptions::default()
            },
        )
        .expect_err("session limit must propagate");
    assert!(matches!(
        error,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
