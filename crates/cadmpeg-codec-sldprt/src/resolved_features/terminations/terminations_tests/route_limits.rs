//! Resource admission for history termination enrichment.

use super::super::enrich_history_extrusion_terminations;
use super::{Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId};
use crate::layout::identity_reference_header::MARKER_VALUE;
use std::collections::BTreeMap;

fn declared_face_fixture(cells: u32) -> (Vec<FeatureHistory>, FeatureInputLane) {
    let anchor = 20;
    let mut payload = vec![0; 260];
    payload.resize(260 + usize::try_from(cells).unwrap() * 20, 0);
    payload[anchor..anchor + 2].copy_from_slice(&[0x0c, 0x8e]);
    payload[anchor + 4] = 1;
    payload[anchor + 18] = 4;
    payload[anchor + 30..anchor + 33].copy_from_slice(&[1, 1, 0]);
    let declaration = b"\xff\xff\x01\x00\x11\x00moSingleFaceRef_w";
    let child = anchor + 33;
    payload[child..child + declaration.len()].copy_from_slice(declaration);
    let body = child + declaration.len();
    payload[body..body + 19].copy_from_slice(&[
        0x53, 0x81, 0x80, 0x80, 2, 0, 0, 0, 0x40, 0, 0, 101, 0, 0, 0, 101, 0, 0, 0,
    ]);
    let control = body + 44;
    payload[control..control + 2].copy_from_slice(&[0x1e, 0x81]);
    payload[control + 2..control + 6].copy_from_slice(&1u32.to_le_bytes());
    payload[control + 10..control + 14].copy_from_slice(&cells.to_le_bytes());
    payload[control + 14..control + 18].copy_from_slice(&[0, 2, 0, 0]);
    payload[control + 22..control + 38].copy_from_slice(&MARKER_VALUE);
    let mut entry = control + 40;
    for _ in 0..cells {
        payload[entry..entry + 4].copy_from_slice(&[0x32, 0x80, 0, 0]);
        payload[entry + 4..entry + 16].fill(1);
        payload[entry + 16..entry + 20].copy_from_slice(&7u32.to_le_bytes());
        entry += 20;
    }
    payload[entry..entry + 8].copy_from_slice(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![Feature {
            id: "extrusion".into(),
            parent: "history".into(),
            xml_tag: "Extrusion".into(),
            tree_parent: None,
            source_id: Some(FeatureSource::try_from("10").unwrap()),
            ordinal: 0,
            name: "extrusion".into(),
            kind: "Feature".into(),
            input_class: Some("moICE_c".into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    }];
    let lane = FeatureInputLane {
        id: "lane#7".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "extrusion-name".into(),
            parent: "lane#7".into(),
            ordinal: 0,
            offset: 10,
            value: "extrusion".into(),
            object_id: ObjectId::from_value(10),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    (histories, lane)
}

#[test]
fn a_declared_face_path_of_more_than_64_cells_is_read() {
    let (mut histories, lane) = declared_face_fixture(70);
    let selections = crate::resolved_features::selections::compact_surface_selections(
        &histories,
        &lane,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(selections.len(), 1);
    assert_eq!(selections[0].components.len(), 70);

    enrich_history_extrusion_terminations(
        &mut histories,
        std::slice::from_ref(&lane),
        &crate::design_read::WalkedStartTags::default(),
        None,
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    )
    .unwrap();
    assert_eq!(
        histories[0].features[0]
            .properties
            .get("EndCondition")
            .map(String::as_str),
        Some("ToFace")
    );
}

#[test]
fn extrusion_delimiters_end_every_successor_through_all() {
    let mut payload = vec![0; 64 * 128];
    let mut features = Vec::new();
    let mut names = Vec::new();
    for index in 0u32..64 {
        let source = index + 1;
        let offset = usize::try_from(index).unwrap() * 128;
        let anchor = offset + 10;
        payload[anchor..anchor + 2].copy_from_slice(&[0x20, 0x86]);
        payload[anchor + 4..anchor + 8].copy_from_slice(&1u32.to_le_bytes());
        payload[anchor + 18..anchor + 22].copy_from_slice(&1u32.to_le_bytes());
        payload[anchor + 30..anchor + 34].copy_from_slice(&[1, 0, 0, 1]);
        payload[anchor + 92] = 1;
        let name = format!("E{index}");
        features.push(Feature {
            id: format!("synthetic:extrusion#{index}"),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: Some(FeatureSource::try_from(source.to_string().as_str()).unwrap()),
            ordinal: source,
            name: name.clone(),
            kind: "Feature".into(),
            input_class: Some("moICE_c".into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        });
        names.push(FeatureInputName {
            id: format!("name#{index}"),
            parent: "lane".into(),
            ordinal: index,
            offset: u64::try_from(offset).unwrap(),
            object_id: ObjectId::from_value(source),
            value: name,
        });
    }
    let mut histories = [FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features,
    }];
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names,
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    enrich_history_extrusion_terminations(
        &mut histories,
        &[lane],
        &crate::design_read::WalkedStartTags::default(),
        None,
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    )
    .unwrap();
    for feature in &histories[0].features {
        assert_eq!(
            feature.properties.get("EndCondition").map(String::as_str),
            Some("ThroughAll")
        );
    }
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn compact_termination_reference_path_rejects_short_parse() {
    let marker = 20;
    let mut payload = vec![0xaa; 100];
    payload[marker - 12..marker - 8].copy_from_slice(&3u32.to_le_bytes());
    payload[marker - 8..marker - 4].copy_from_slice(&[0, 2, 0, 0]);
    payload[marker..marker + 16].copy_from_slice(&MARKER_VALUE);
    payload[marker + 16..marker + 18].copy_from_slice(&[0, 0]);
    let entry = marker + 18;
    payload[entry..entry + 4].copy_from_slice(&[0x32, 0x80, 0, 0]);
    payload[entry + 4..entry + 16].fill(1);
    payload[entry + 16..entry + 20].copy_from_slice(&7u32.to_le_bytes());
    assert!(
        super::super::compact_termination_reference_path_at(&payload, marker).is_none(),
        "truncated component path (1 of 3) must be rejected"
    );
}

#[test]
fn compact_termination_reference_path_reads_intermediate_entry_without_local_id() {
    let marker = 16;
    let mut payload = Vec::new();
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&4u32.to_le_bytes());
    payload.extend_from_slice(&[0, 2, 0, 0]);
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&MARKER_VALUE);
    payload.extend_from_slice(&[0, 0]);
    let push_entry = |buf: &mut Vec<u8>, instance: u16, fill: u8, local_id: Option<u32>| {
        buf.extend_from_slice(&[instance.to_le_bytes()[0], instance.to_le_bytes()[1], 0, 0]);
        buf.extend_from_slice(&[fill; 12]);
        if let Some(id) = local_id {
            buf.extend_from_slice(&id.to_le_bytes());
        }
    };
    push_entry(&mut payload, 0x8125, 1, Some(2));
    push_entry(&mut payload, 0x814c, 2, None);
    push_entry(&mut payload, 0x8120, 3, Some(0));
    payload.extend_from_slice(&[0; 8]);
    push_entry(&mut payload, 0x8125, 4, Some(3));
    payload.extend_from_slice(&[0; 16]);
    let entries = super::super::compact_termination_reference_path_at(&payload, marker)
        .expect("complete 4-entry path with identifier-less intermediate entry must parse");
    assert_eq!(entries.len(), 4);
    assert_eq!(entries[0].local_id, Some(2));
    assert_eq!(entries[1].instance, Some(0x814c));
    assert_eq!(entries[1].local_id, None);
    assert_eq!(entries[2].instance, Some(0x8120));
    assert_eq!(entries[2].local_id, Some(0));
    assert_eq!(entries[3].local_id, Some(3));
}

#[test]
fn compact_termination_reference_path_counts_null_pointers_with_gaps() {
    struct Case<'a> {
        gap1: &'a [u8],
        gap2: &'a [u8],
        tail_gap: &'a [u8],
        trailer: &'a [u8],
        end: &'a [u8],
    }
    let cases = [
        Case {
            gap1: &[0; 4],
            gap2: &[0; 8],
            tail_gap: &[0; 8],
            trailer: &[0; 10],
            end: &[1, 0, 0, 0],
        },
        Case {
            gap1: &[6, 0, 0, 0],
            gap2: &[6, 0, 0, 0],
            tail_gap: &[1, 0, 0, 0],
            trailer: &[0; 10],
            end: &[1, 0, 0, 0],
        },
        Case {
            gap1: &[0; 4],
            gap2: &[0; 4],
            tail_gap: &[0; 4],
            trailer: &[0; 6],
            end: &[1, 0, 0, 0],
        },
        Case {
            gap1: &[],
            gap2: &[],
            tail_gap: &[],
            trailer: &[0; 10],
            end: &[1, 0, 0, 0],
        },
        Case {
            gap1: &[6, 0, 0, 0],
            gap2: &[6, 0, 0, 0],
            tail_gap: &[],
            trailer: &[0; 8],
            end: &[0x28, 0x23, 0, 0, 0, 0, 0, 0],
        },
    ];
    for case in cases {
        let marker = 16;
        let mut payload = Vec::new();
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&5u32.to_le_bytes());
        payload.extend_from_slice(&[0, 2, 0, 0]);
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&MARKER_VALUE);
        payload.extend_from_slice(&[0, 0]);
        let push_entry = |buf: &mut Vec<u8>, instance: u16, fill: u8, local_id: u32| {
            buf.extend_from_slice(&[instance.to_le_bytes()[0], instance.to_le_bytes()[1], 0, 0]);
            buf.extend_from_slice(&[fill; 12]);
            buf.extend_from_slice(&local_id.to_le_bytes());
        };
        push_entry(&mut payload, 0x803d, 1, 2);
        payload.extend_from_slice(case.gap1);
        push_entry(&mut payload, 0x80c5, 2, 1);
        payload.extend_from_slice(case.gap2);
        payload.extend_from_slice(&[0, 0]);
        push_entry(&mut payload, 0x803d, 3, 3);
        payload.extend_from_slice(case.tail_gap);
        payload.extend_from_slice(&[0, 0]);
        payload.extend_from_slice(case.trailer);
        payload.extend_from_slice(case.end);
        let entries = super::super::compact_termination_reference_path_at(&payload, marker)
            .expect("5-slot path with 3 entries and 2 null pointers must parse");
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].local_id, Some(2));
        assert_eq!(entries[1].local_id, Some(1));
        assert_eq!(entries[2].local_id, Some(3));
    }
}

#[test]
fn ambiguous_exact_terminations_do_not_fall_back_to_grouped_blind() {
    let mut payload = vec![0; 300];
    for anchor in [20, 140] {
        payload[anchor..anchor + 2].copy_from_slice(&[0x20, 0x86]);
        payload[anchor + 4..anchor + 8].copy_from_slice(&1u32.to_le_bytes());
        payload[anchor + 18..anchor + 22].copy_from_slice(&1u32.to_le_bytes());
        payload[anchor + 30..anchor + 34].copy_from_slice(&[1, 0, 0, 1]);
        payload[anchor + 92] = 1;
    }
    let mut parameters = BTreeMap::new();
    parameters.insert(cadmpeg_core::nonblank_literal!("D1"), "10mm".into());
    let mut histories = [FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![Feature {
            id: "extrusion".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: Some(FeatureSource::try_from("1").unwrap()),
            ordinal: 1,
            name: "E0".into(),
            kind: "Feature".into(),
            input_class: Some("moICE_c".into()),
            suppressed: false,
            parameters,
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    }];
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![
            FeatureInputName {
                id: "name#0".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 10,
                object_id: ObjectId::from_value(1),
                value: "E0".into(),
            },
            FeatureInputName {
                id: "scalar-name".into(),
                parent: "lane".into(),
                ordinal: 1,
                offset: 280,
                object_id: None,
                value: "D1".into(),
            },
        ],
        scalars: vec![crate::records::FeatureInputScalar {
            id: "scalar#0".into(),
            parent: "lane".into(),
            feature_ref: None,
            ordinal: 0,
            offset: 280,
            object_id: None,
            name: "scalar-name".into(),
            value: cadmpeg_ir::scalar::FiniteReal::new(0.01),
            role: crate::records::FeatureInputScalarRole::Native,
            operands: Vec::new(),
            archive_class: None,
            archive_object_id: None,
        }],
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    enrich_history_extrusion_terminations(
        &mut histories,
        &[lane],
        &crate::design_read::WalkedStartTags::default(),
        None,
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    )
    .unwrap();
    assert_eq!(
        histories[0].features[0]
            .properties
            .get("EndCondition")
            .map(String::as_str),
        None
    );
}
