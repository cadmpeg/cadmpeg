// SPDX-License-Identifier: Apache-2.0

fn one_compressed_section() -> Vec<u8> {
    let mut data = b"#SolidPrimdata\n".to_vec();
    data.extend_from_slice(&[0x1f, 0x9d, 0x10, 0x41, 0x84, 0x0c, 0x01]);
    data
}

#[test]
fn compressed_section_recovery_propagates_resource_limits() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    let bytes = one_compressed_section();
    let section =
        super::super::Section::scan("SolidPrimdata".into(), 0, bytes.len(), Some(3), &bytes)
            .expect("section");
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_total = 2;
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("root");
    let mut losses = Vec::new();
    let error = super::super::expanded_sections(&ctx, &bytes, &[section], &mut losses)
        .expect_err("resource refusal");
    assert!(
        matches!(error, cadmpeg_core::CodecError::ResourceLimit(refusal) if refusal.dimension == ResourceDimension::DecompressedBytes)
    );
    assert!(losses.is_empty());
}

#[test]
fn compressed_section_above_the_per_expansion_allowance_is_skipped_with_a_loss() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let mut bytes = b"#SolidPrimdata\n".to_vec();
    bytes.extend_from_slice(&[0x1f, 0x9d, 0x10, 0x41, 0x58, 0x02]);
    let split = bytes.len();
    bytes.extend(one_compressed_section());
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 4;
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("root");
    let sections = [
        super::super::Section::scan("SolidPrimdata".into(), 0, split, Some(5), &bytes)
            .expect("oversized section extent"),
        super::super::Section::scan("SolidPrimdata".into(), split, bytes.len(), Some(3), &bytes)
            .expect("good section extent"),
    ];
    let mut losses = Vec::new();
    let expanded = super::super::expanded_sections(&ctx, &bytes, &sections, &mut losses)
        .expect("the oversized section does not refuse the decode");
    assert_eq!(expanded.len(), 1);
    assert_eq!(expanded[0].data, b"ABC");
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].section_offset, 0);
    assert_eq!(losses[0].cause, cadmpeg_ir::unknown::part::Cause::Undecoded);
    assert!(losses[0]
        .message
        .contains("declared expansion of 5 bytes exceeds the limit of 4 bytes"));
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn overlapping_toc_row_tables_stop_at_the_input_length_with_one_loss() {
    let header = b"#UGC_TOC a 99999999 1\n";
    let data = header.repeat(2);
    let mut losses = Vec::new();
    assert!(super::super::toc_sections(&data, 0, &mut losses).is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::TocScanCapped.kind()
    );
    assert!(losses[0]
        .message
        .contains(&format!("the TOC header at offset {} ", header.len())));
}

#[test]
fn toc_delimited_headers_need_a_directory_listing() {
    let mut data = b"#UGC_TOC 2 1 0 0\nListed 0 0 0\nOther 0 0 0\n".to_vec();
    let body_start = data.len();
    data.extend_from_slice(b"\xf1#Listed\nabc\xf1#Unlisted\ndef\xf1#Other\nghi");
    let sections = super::super::scan_sections(&data, body_start).expect("sections");
    let names = sections
        .iter()
        .map(|section| section.section.raw_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["Listed", "Other"]);
}

#[test]
fn complete_legacy_directory_admits_more_than_4096_entries() {
    let count = 4097;
    let mut bytes = format!(
        "#Pro/ENGINEER  TM  Version H-01-21\n@Toc 52 0\n0 52 ->\n@entry 53 10\n1 53 [{count}]\n"
    )
    .into_bytes();
    let row_len = "2 53 BasicData 00000000 0000000e 0 983####\n".len();
    let first_offset = bytes.len() + count * row_len;
    for index in 0..count {
        let offset = first_offset + index * 14;
        bytes.extend_from_slice(
            format!("2 53 BasicData {offset:08x} 0000000e 0 983####\n").as_bytes(),
        );
    }
    for _ in 0..count {
        bytes.extend_from_slice(b"#BasicData\nabc");
    }
    {
        let sections = super::super::legacy_sections(
            &bytes,
            super::super::legacy_directory_rows(&bytes, 0),
            &mut Vec::new(),
        );
        assert_eq!(sections.len(), count);
    };
}

#[test]
fn toc_directory_row_with_bad_header_reports_loss() {
    let mut data = b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n".to_vec();
    let header_base = data.len();
    let toc_header = b"#UGC_TOC 2 2 32\n";
    let valid_rel = toc_header.len() + 64;
    let body_start = header_base + valid_rel;
    let valid_section = b"#BasicData\nabc";
    let bad_section = b"#WrongName\ndef";
    let valid_row = format!(
        "{:<31}\n",
        format!("BasicData {valid_rel:x} {:x} 0", valid_section.len())
    );
    let bad_row = format!(
        "{:<31}\n",
        format!(
            "Missing {:x} {:x} 0",
            valid_rel + valid_section.len(),
            bad_section.len()
        )
    );
    data.extend_from_slice(toc_header);
    data.extend_from_slice(valid_row.as_bytes());
    data.extend_from_slice(bad_row.as_bytes());
    assert_eq!(data.len(), body_start);
    data.extend_from_slice(valid_section);
    data.extend_from_slice(bad_section);
    let scan = super::super::scan_bytes_ok(data);
    assert_eq!(scan.framing.sections.len(), 1);
    assert!(
        scan.framing
            .local_work_cap_losses
            .iter()
            .any(|loss| loss.message.contains("Missing")),
        "expected loss for unverified TOC row, got {:?}",
        scan.framing.local_work_cap_losses
    );
}

#[test]
fn legacy_directory_row_with_bad_header_reports_loss() {
    let mut bytes =
        b"#Pro/ENGINEER  TM  Version H-01-21\n@Toc 52 0\n0 52 ->\n@entry 53 10\n1 53 [2]\n"
            .to_vec();
    let row_len = "2 53 BasicData 00000000 0000000e 0 983####\n".len();
    let first_offset = bytes.len() + 2 * row_len;
    let second_offset = first_offset + 14;
    bytes.extend_from_slice(
        format!("2 53 BasicData {first_offset:08x} 0000000e 0 983####\n").as_bytes(),
    );
    bytes.extend_from_slice(
        format!("2 53 MissingXX {second_offset:08x} 0000000e 0 983####\n").as_bytes(),
    );
    bytes.extend_from_slice(b"#BasicData\nabc");
    bytes.extend_from_slice(b"#WrongName\ndef");
    let mut losses = Vec::new();
    let sections = super::super::legacy_sections(
        &bytes,
        super::super::legacy_directory_rows(&bytes, 0),
        &mut losses,
    );
    assert_eq!(sections.len(), 1);
    assert!(
        losses.iter().any(|loss| loss.message.contains("MissingXX")),
        "expected loss for unverified legacy row, got {losses:?}",
    );
}
