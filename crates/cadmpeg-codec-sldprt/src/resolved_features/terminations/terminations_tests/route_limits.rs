//! Resource admission for history termination enrichment.

use super::super::enrich_history_extrusion_terminations;
use super::{Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId};
use crate::layout::identity_reference_header::MARKER_VALUE;
use std::collections::BTreeMap;

/// A path whose first cell has no local identifier, which only the legacy reader takes.
fn legacy_face_fixture(cells: u32) -> (Vec<FeatureHistory>, FeatureInputLane) {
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
    for cell in 0..cells {
        payload[entry..entry + 4].copy_from_slice(&[0x32, 0x80, 0, 0]);
        payload[entry + 4..entry + 16].fill(1);
        if cell == 0 {
            entry += 16;
            continue;
        }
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
fn extrusion_termination_enrichment_refuses_nesting_limit() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    let (histories, lane) = legacy_face_fixture(2);
    let arena = DecodeArena::new();
    let (service, _) =
        DecodeContext::from_root_bytes(&lane.native_payload, &arena, &DecodePolicy::service())
            .unwrap();
    let mut admitted = histories.clone();
    enrich_history_extrusion_terminations(
        &service,
        &mut admitted,
        std::slice::from_ref(&lane),
        &crate::resolved_features::extrusion_start::WalkedStartTags::default(),
    )
    .unwrap();
    assert_eq!(
        admitted[0].features[0]
            .properties
            .get("EndCondition")
            .map(String::as_str),
        Some("ToFace")
    );
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 1;
    let (limited, _) =
        DecodeContext::from_root_bytes(&lane.native_payload, &arena, &policy).unwrap();
    let mut refused = histories;
    let error = enrich_history_extrusion_terminations(
        &limited,
        &mut refused,
        std::slice::from_ref(&lane),
        &crate::resolved_features::extrusion_start::WalkedStartTags::default(),
    )
    .unwrap_err();
    assert!(
        matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::RecursionDepth)
    );
}

#[test]
fn a_legacy_face_path_of_more_than_64_cells_is_read() {
    let (histories, lane) = legacy_face_fixture(70);
    let selections = crate::resolved_features::selections::compact_surface_selections(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &histories,
        &lane,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(selections.len(), 1);
    assert_eq!(selections[0].components.len(), 70);
}

#[test]
fn compact_surface_selections_refuses_legacy_path_nesting_limit() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    let (histories, lane) = legacy_face_fixture(2);
    let arena = DecodeArena::new();
    let (service, _) =
        DecodeContext::from_root_bytes(&lane.native_payload, &arena, &DecodePolicy::service())
            .unwrap();
    let selections = crate::resolved_features::selections::compact_surface_selections(
        &service,
        &histories,
        &lane,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(selections.len(), 1);
    assert_eq!(selections[0].components.len(), 2);
    assert_eq!(selections[0].components[1].local_id, Some(7));
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 1;
    let (limited, _) =
        DecodeContext::from_root_bytes(&lane.native_payload, &arena, &policy).unwrap();
    let error = crate::resolved_features::selections::compact_surface_selections(
        &limited,
        &histories,
        &lane,
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(
        matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::RecursionDepth)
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
        &ctx,
        &mut histories,
        &[lane],
        &crate::resolved_features::extrusion_start::WalkedStartTags::default(),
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
fn legacy_face_path_search_ends_where_equal_readings_repeat() {
    const ENTRIES: usize = 60;
    let mut payload = Vec::new();
    for _ in 0..ENTRIES {
        payload.extend([0x32, 0x80, 0, 0]);
        payload.extend([1; 12]);
        payload.extend([0; 4]);
    }
    payload.extend([1; 8]);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut search = super::super::LegacyFacePathSearch {
        ctx: &ctx,
        payload: &payload,
        entries: Vec::new(),
        complete: None,
        ambiguous: false,
        failed: std::collections::HashSet::new(),
    };
    assert!(!search.visit(0, ENTRIES, false).unwrap());
    assert!(search.complete.is_none());
    assert!(!search.ambiguous);
}
