// SPDX-License-Identifier: Apache-2.0

mod aggregation;
mod sections;

#[track_caller]
fn whole_section<'a>(name: &str, data: &'a [u8]) -> super::ScannedSection<'a> {
    super::Section::scan(name.to_string(), 0, data.len(), None, data).expect("bounded section")
}

#[test]
fn banner_release_major_reads_the_creo_banner() {
    let header = b"#UGC:2 PART 2149 1860 800 1 1 15 4100 2023294 000002cc \
#-END_OF_UGC_HEADER
";
    let toc = b"#UGC_TOC 2 32 81 17
";
    for (banner, release) in [
        (
            &b"#Creo  TM  10.0  (c) 2023 by PTC Inc.  All Rights Reserved. 10.0.2.0
"[..],
            Some(10),
        ),
        (
            &b"#Creo  TM  12  (c) 2025 by PTC Inc.  All Rights Reserved. 12.4.1.0
"[..],
            Some(12),
        ),
        (
            &b"#Creo  TM  4.0  (c) 2017 by PTC Inc.  All Rights Reserved. M050
"[..],
            Some(4),
        ),
        (
            &b"#Pro/ENGINEER  TM  Wildfire 5.0  (c) 2009
"[..],
            None,
        ),
        (
            &b"#Creo  TM  x.0  (c)
"[..],
            None,
        ),
    ] {
        let mut data = header.to_vec();
        data.extend_from_slice(banner);
        data.extend_from_slice(toc);
        assert_eq!(super::banner_release_major(&data), release);
    }
    let mut after_toc = b"#UGC:2 PART
"
    .to_vec();
    after_toc.extend_from_slice(toc);
    after_toc.extend_from_slice(
        b"#-END_OF_UGC_HEADER
#Creo  TM  4.0
",
    );
    assert_eq!(super::banner_release_major(&after_toc), None);
    let mut no_newline = header[..header.len() - 1].to_vec();
    no_newline.extend_from_slice(
        b"#Creo  TM  4.0
",
    );
    no_newline.extend_from_slice(toc);
    assert_eq!(super::banner_release_major(&no_newline), None);
}

#[test]
fn duplicate_two_chart_rows_are_recorded_as_ambiguous() {
    use std::collections::BTreeSet;

    let mut payload = b"topol_ref_data\0".to_vec();
    let row = [
        7, 0, 4, 1, 0xf6, 0xfc, 3, 0x0f, 0xe4, 0x0d, 0x18, 0xe4, 0x0f, 0x18, 0x0d, 0x0d, 0x18,
        0xe4, 0x0f, 10, 11, 8, 9, 0, 0, 0xe3, 0xe1, 0xe3,
    ];
    payload.extend_from_slice(&row);
    let end = payload.len();
    payload.extend_from_within(..);
    let sections = [
        super::Section::scan("body".to_string(), 0, end, None, &payload).expect("first section"),
        super::Section::scan("body".to_string(), end, payload.len(), None, &payload)
            .expect("second section"),
    ];
    let scan = crate::decode::with_service_context(|ctx| {
        super::two_chart_pcurves_with_modes(
            ctx,
            &super::curve_sections(
                &sections,
                &BTreeSet::from([10, 11]),
                crate::loss::CreoLossCode::VisibGeomCurveUntransferred,
                &mut Vec::new(),
            ),
            &mut Vec::new(),
        )
    })
    .expect("scan rows");
    assert!(scan.samples.is_empty());
    assert_eq!(scan.ambiguous_ids, BTreeSet::from([7]));
}

#[test]
fn same_section_duplicate_two_chart_rows_are_recorded_as_ambiguous() {
    use std::collections::BTreeSet;

    let mut payload = b"topol_ref_data\0".to_vec();
    let row = [
        7, 0, 4, 1, 0xf6, 0xfc, 3, 0x0f, 0xe4, 0x0d, 0x18, 0xe4, 0x0f, 0x18, 0x0d, 0x0d, 0x18,
        0xe4, 0x0f, 10, 11, 8, 9, 0, 0, 0xe3, 0xe1, 0xe3,
    ];
    payload.extend_from_slice(&row);
    payload.extend_from_slice(&row);
    let sections = [
        super::Section::scan("body".to_string(), 0, payload.len(), None, &payload)
            .expect("single section"),
    ];
    let scan = crate::decode::with_service_context(|ctx| {
        super::two_chart_pcurves_with_modes(
            ctx,
            &super::curve_sections(
                &sections,
                &BTreeSet::from([10, 11]),
                crate::loss::CreoLossCode::VisibGeomCurveUntransferred,
                &mut Vec::new(),
            ),
            &mut Vec::new(),
        )
    })
    .expect("scan rows");
    assert!(scan.samples.is_empty());
    assert_eq!(scan.ambiguous_ids, BTreeSet::from([7]));
}

mod framing;

#[test]
fn duplicate_primitive_section_namespace_is_refused() {
    {
        let section = |source_offset| super::ExpandedSection {
            name: "SolidPrimdata".to_owned(),
            source_offset,
            compressed_length: 0,
            data: Vec::new(),
        };
        let error = crate::decode::with_service_context(|ctx| {
            super::scan_primitives(ctx, &[section(1), section(2)])
                .map(|scan| scan.scalar_arrays.len())
        })
        .expect_err("distinct sections cannot share primitive identity");
        assert!(matches!(error, cadmpeg_core::CodecError::Malformed { .. }));
    };
}

mod datum_admission;
mod parent_features;
mod part_isolation;
mod unit_selection;

#[test]
fn a_scan_ends_a_feature_row_at_the_row_of_an_unlisted_sketch() {
    // Extrusion 42 is listed. No other record names sketch 41.
    let scan = super::scan_bytes_ok(crate::test_support::build_prt(
        "c",
        &[
            (
                "AllFeatur",
                b"\x2a\xeb\x04\xe3\xf6\x83\x95\xe1\x01\xe3\x29\xeb\x04\xe3\xf6\x83\xb5\xe1\x01\xe3"
                    .to_vec(),
            ),
            ("MdlStatus", b"Protrusion id 42\0".to_vec()),
        ],
    ));
    let [row] = scan.features.rows.as_slice() else {
        panic!("one feature row: {:?}", scan.features.rows);
    };
    assert_eq!(row.feature_id, 42);
    assert_eq!(*row.body, *b"\xeb\x04\xe3\xf6\x83\x95\xe1\x01\xe3");
}
