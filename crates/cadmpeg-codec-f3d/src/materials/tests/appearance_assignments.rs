// SPDX-License-Identifier: Apache-2.0

use cadmpeg_f3d_native::bytes::lp_utf16_bytes;

#[test]
fn record_node_candidate_scans_from_start_without_preceding_library_marker() {
    let node_guid = "1b5e92d0-eade-40d5-ab4d-35af2eb411b4";
    let token = "674E6024-4294-4322-B572-A88F64F0DA77_Post2015_Post2015";
    let nodes = cadmpeg_f3d_native::history_records::fast_map::FastMap::from_iter([(
        node_guid.to_owned(),
        42_u64,
    )]);
    let strings = vec![
        (0, node_guid.to_owned()),
        (80, token.to_owned()),
        (
            200,
            cadmpeg_f3d_native::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID.to_owned(),
        ),
    ];
    // Material origin (caller checks `record_node_candidate == Some(frame.entity_id)`).
    assert_eq!(
        crate::materials::record_node_candidate(&strings, 1, &nodes),
        Some(42)
    );
    // Set origin: the appearance library follows the token (caller keeps
    // `(entity, token)` when `own_visual == index`).
    let strings = vec![
        (0, node_guid.to_owned()),
        (80, token.to_owned()),
        (
            200,
            cadmpeg_f3d_native::records::presentation::APPEARANCE_LIBRARY_ID.to_owned(),
        ),
    ];
    let own = crate::materials::StoredAppearance {
        visual: 1,
        origin: crate::materials::AppearanceOrigin::Set,
        is_entry: false,
    };
    let out = crate::materials::body_record_appearances(&strings, &nodes, Some(&own), 42);
    assert_eq!(
        out,
        [(
            42,
            cadmpeg_f3d_native::records::references::DesignVisualToken::try_from(token.to_owned())
                .unwrap()
        )]
    );
}

#[test]
fn browser_body_appearance_joins_through_browser_node_guid() {
    let mut bytes = vec![0u8; 8];
    let records = [
        (
            "1b5e92d0-eade-40d5-ab4d-35af2eb411b4",
            "674E6024-4294-4322-B572-A88F64F0DA77_Post2015_Post2015",
            37_251u64,
        ),
        (
            "a349885b-a9b6-4b79-a9c9-7976717ee6be",
            "4218E352-E25F-423E-8DCD-527E5148C2F6_Post2015_Post2015",
            37_441u64,
        ),
    ];
    let mut frames = Vec::new();
    for (idx, (node_guid, visual, entity_suffix)) in records.iter().enumerate() {
        let start = bytes.len();
        for value in [
            "e966e81d-2581-4d41-821d-839938974425",
            node_guid,
            "DE897CF7-F483-4D31-A2D8-41671FE36D3D",
            "C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C",
            "PrismMaterial-018",
            "ba2d3026-32c4-4584-b0e1-a738e387fa35",
            visual,
            "BA5EE55E-9982-449B-9D66-9F036540E140",
            "Prism-090",
        ] {
            bytes.extend(lp_utf16_bytes(value).expect("fixture UTF-16 code-unit count fits u32"));
        }
        let node_start = bytes.len();
        let entity_id = u64::try_from(idx + 1).expect("entity id");
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.extend_from_slice(b"001");
        bytes.extend_from_slice(&u32::try_from(entity_id).unwrap().to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend(lp_utf16_bytes(node_guid).expect("fixture UTF-16 code-unit count fits u32"));
        bytes.push(0);
        bytes.extend([0x01, 0x01]);
        bytes.extend(entity_suffix.to_le_bytes());
        bytes.extend([0x00, 0x00]);
        let end = bytes.len();
        let _ = start;
        frames.push((entity_id, node_start, end));
    }
    let meta = crate::metastream::MetaStream {
        types: vec![
            cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
                byte_offset: 0,
                type_guid: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                    cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID.to_owned(),
                )
                .unwrap(),
                type_guid_offset: 0,
                base_type_guid: cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
                    value: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                        cadmpeg_f3d_native::records::DATA_MODEL_BASE_TYPE_GUID.to_owned(),
                    )
                    .unwrap(),
                    offset: 0,
                },
                module: "Fusion".to_owned(),
                version: cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_VERSION,
                version_offset: 0,
                entities: cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                    frames.iter().map(|(id, _, _)| *id).collect(),
                ),
            },
        ],
        records: Vec::new(),
        secondary_records: Vec::new(),
    };
    let primary_frames: Vec<_> = frames
        .iter()
        .map(
            |&(entity_id, start, end)| crate::design::decode::meta::DesignPrimaryFrame {
                entity_id,
                class_tag: "001".to_owned().try_into().unwrap(),
                start,
                member_end: end,
                end,
                design_type: &meta.types[0],
            },
        )
        .collect();
    let mut losses = Vec::new();
    let nodes = crate::design::decode::presentation::browser_node_entities(
        &bytes,
        &meta,
        &primary_frames,
        &mut losses,
    )
    .expect("browser node entities");
    assert!(losses.is_empty(), "{losses:?}");
    let strings = crate::materials::lp_utf16_strings(&bytes);
    let own = crate::materials::StoredAppearance::read(&strings, |_| None);
    let out = crate::materials::body_record_appearances(&strings, &nodes, own.as_ref(), 0);
    assert_eq!(
        out,
        [
            (
                37_251,
                cadmpeg_f3d_native::records::references::DesignVisualToken::try_from(
                    records[0].1.to_string()
                )
                .unwrap()
            ),
            (
                37_441,
                cadmpeg_f3d_native::records::references::DesignVisualToken::try_from(
                    records[1].1.to_string()
                )
                .unwrap()
            ),
        ]
    );
    assert!(
        crate::materials::face_appearance_assignments(&bytes).is_empty(),
        "a body-owned visual marker is not also a face assignment"
    );
}

#[test]
fn legacy_face_appearance_assignment_decodes_both_variable_width_forms() {
    let face_guid = "cd92d0f6-5b31-4bbf-84ae-4611f435537e";
    let visual_guid = "F0EF16AD-4AD3-4D25-9AA8-ECF48936A48F_Post2015";
    let first = legacy_face_appearance_entry(
        face_guid,
        [0.25, 0.5, 0.75, 1.0],
        visual_guid,
        0,
        None,
        "Prism-042",
    );
    let second = legacy_face_appearance_entry(
        "e6c14fe2-6c11-4a22-8ccc-c10fba912345",
        [0.75, 0.25, 0.5, 1.0],
        "A1C44310-E91B-4B59-B527-18265C123456_Post2015",
        1,
        Some("X"),
        "PrismOpaque",
    );
    assert_ne!(first.len(), second.len());

    let mut bytes = vec![0u8; 8];
    bytes.extend(first);
    bytes.extend(second);
    let out = crate::materials::face_appearance_assignments(&bytes);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].face_guid, face_guid);
    assert_eq!(&*out[0].visual_guid, visual_guid);
    assert_eq!(
        out[0].color,
        Some(cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0).expect("valid color"))
    );
    assert_eq!(
        out[1].color,
        Some(cadmpeg_ir::topology::Color::new(0.75, 0.25, 0.5, 1.0).expect("valid color"))
    );
}

fn legacy_face_appearance_entry(
    face_guid: &str,
    color: [f32; 4],
    visual_guid: &str,
    selector_kind: u8,
    display_name: Option<&str>,
    selector: &str,
) -> Vec<u8> {
    let mut bytes = lp_utf16_bytes(face_guid).expect("fixture UTF-16 code-unit count fits u32");
    for component in color {
        bytes.extend(component.to_le_bytes());
    }
    bytes.extend([1, 1]);
    bytes.extend([0; 9]);
    bytes.push(selector_kind);
    bytes.extend(lp_utf16_bytes(visual_guid).expect("fixture UTF-16 code-unit count fits u32"));
    bytes.extend(
        lp_utf16_bytes("BA5EE55E-9982-449B-9D66-9F036540E140")
            .expect("fixture UTF-16 code-unit count fits u32"),
    );
    if let Some(display_name) = display_name {
        bytes
            .extend(lp_utf16_bytes(display_name).expect("fixture UTF-16 code-unit count fits u32"));
    } else {
        bytes.extend(0_u32.to_le_bytes());
    }
    bytes.extend(lp_utf16_bytes(selector).expect("fixture UTF-16 code-unit count fits u32"));
    bytes.extend(0_f32.to_le_bytes());
    bytes.extend(1_f32.to_le_bytes());
    bytes
}

#[test]
fn modern_face_appearance_assignment_uses_second_framed_lowercase_guid() {
    let unrelated_guid = "11111111-1111-1111-1111-111111111111";
    let first_guid = "22222222-2222-2222-2222-222222222222";
    let face_guid = "33333333-3333-3333-3333-333333333333";
    let visual_guid = "F0EF16AD-4AD3-4D25-9AA8-ECF48936A48F_Post2015";
    let mut bytes =
        lp_utf16_bytes(unrelated_guid).expect("fixture UTF-16 code-unit count fits u32");
    bytes.extend(lp_utf16_bytes(first_guid).expect("fixture UTF-16 code-unit count fits u32"));
    bytes.extend([0xa5; 8]);
    bytes.extend([0; 8]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([1, 1, 0, 0, 0]);
    bytes.extend(lp_utf16_bytes(face_guid).expect("fixture UTF-16 code-unit count fits u32"));
    bytes.extend([0; 12]);
    bytes.extend(1_f32.to_le_bytes());
    bytes.extend([1, 1]);
    bytes.extend([0; 10]);
    for value in [visual_guid, "08861000-1D69-CF2A-C082-CBD98E7E5D7F"] {
        bytes.extend(lp_utf16_bytes(value).expect("fixture UTF-16 code-unit count fits u32"));
    }
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(
        lp_utf16_bytes("005E1000-55CE-AFB6-81A1-36E3EF077C5F")
            .expect("fixture UTF-16 code-unit count fits u32"),
    );
    let out = crate::materials::face_appearance_assignments(&bytes);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].face_guid, face_guid);
    assert_eq!(&*out[0].visual_guid, visual_guid);
    assert_eq!(out[0].color, None);
    let unread = |bytes: &[u8]| {
        let (entries, _) = crate::materials::record_face_appearances(bytes, Some(19));
        entries.unread
    };
    assert!(unread(&bytes).is_empty());

    let mut malformed = bytes;
    let first_gap_at = lp_utf16_bytes(unrelated_guid)
        .expect("fixture UTF-16 code-unit count fits u32")
        .len()
        + lp_utf16_bytes(first_guid)
            .expect("fixture UTF-16 code-unit count fits u32")
            .len();
    malformed[first_gap_at + 8] = 1;
    assert!(crate::materials::face_appearance_assignments(&malformed).is_empty());
    assert_eq!(unread(&malformed), [face_guid]);
}
