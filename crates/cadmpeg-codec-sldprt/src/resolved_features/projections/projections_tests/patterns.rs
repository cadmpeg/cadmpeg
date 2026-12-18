//! Compact pattern face seed projection tests.

use crate::records::{
    Feature as NativeFeature, FeatureHistory, FeatureInputComponentPathEntry, FeatureInputLane,
    FeatureInputName, FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind,
    FeatureSource,
};
use std::collections::BTreeMap;

fn pattern_fixture() -> (FeatureHistory, FeatureInputLane) {
    let native = |id: &str, source: &str| NativeFeature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source).expect("source identity")),
        ordinal: 0,
        name: id.into(),
        kind: "Feature".into(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native("producer-native", "10"),
            native("pattern-native", "20"),
        ],
    };
    let mut signature = [0u8; 12];
    signature[4..8].copy_from_slice(&10_u32.to_le_bytes());
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0; 16].into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            object_id: None,
            value: "pattern-native".into(),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: vec![FeatureInputSurfaceSelection {
            id: "seed".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            selector: 0,
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "name".into(),
            feature_ref: "pattern-native".into(),
            producer_feature_refs: vec!["producer-native".into()],
            terminal_feature_ref: Some("producer-native".into()),
            components: vec![FeatureInputComponentPathEntry {
                instance: Some(0x8020),
                type_signature: signature.into(),
                local_id: Some(7),
            }],
        }],
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    (history, lane)
}

#[test]
fn pattern_surface_selection_keeps_the_producer_and_local_identity() {
    let (history, lane) = pattern_fixture();
    let [selection] = lane.surface_selections.as_slice() else {
        panic!("one surface selection");
    };
    assert_eq!(selection.feature_ref, history.features[1].id);
    assert_eq!(
        selection.terminal_feature_ref.as_deref(),
        Some(history.features[0].id.as_str())
    );
    assert_eq!(
        selection.producer_feature_refs,
        [history.features[0].id.clone()]
    );
    assert_eq!(selection.components[0].local_id, Some(7));
}

#[test]
fn surface_provenance_does_not_invent_linear_or_mirror_seeds() {
    for class in ["moLPattern_c", "moMirrorPattern_c", "moMirrorSolid_c"] {
        let (mut history, lane) = pattern_fixture();
        history.features[1].input_class = Some(class.into());
        let patterns = crate::resolved_features::patterns::pattern_operands(
            &[],
            std::slice::from_ref(&history),
            std::slice::from_ref(&lane),
            None,
        )
        .expect("pattern reading");
        assert!(patterns
            .get("pattern-native")
            .is_none_or(|pattern| pattern.seeds.is_empty()));
        assert_eq!(
            lane.surface_selections[0].terminal_feature_ref.as_deref(),
            Some("producer-native")
        );
    }
}

#[test]
fn mirror_compact_plane_source_selects_one_datum() {
    let (mut history, mut lane) = pattern_fixture();
    history.features[0].input_class = Some("moRefPlane_c".into());
    history.features[1].input_class = Some("moMirrorPattern_c".into());
    let mut bytes = vec![0; 138];
    bytes[0..4].copy_from_slice(&10u32.to_le_bytes());
    bytes[14] = 1;
    for offset in [15, 47, 79, 111] {
        bytes[offset..offset + 8].copy_from_slice(&1.0f64.to_le_bytes());
    }
    bytes[122..126].copy_from_slice(&4u32.to_le_bytes());
    bytes[126..130].fill(0xff);
    lane.native_payload = bytes.into();
    let histories = [history.clone()];
    let patterns = crate::resolved_features::patterns::pattern_operands(
        &[],
        &histories,
        std::slice::from_ref(&lane),
        None,
    )
    .expect("pattern operands");
    assert_eq!(
        patterns["pattern-native"].plane_sources,
        [&histories[0].features[0]]
    );
    let mut duplicate = history.features[0].clone();
    duplicate.id = "other-plane".into();
    history.features.push(duplicate);
    let histories = [history];
    let lanes = [lane];
    let patterns =
        crate::resolved_features::patterns::pattern_operands(&[], &histories, &lanes, None)
            .expect("pattern operands");
    assert!(patterns["pattern-native"].plane_sources.is_empty());
}

/// A mirror whose plane is a padded declared `moCompRefPlane_c` record names
/// the principal plane that the record's selector names; the plane table of
/// the nodes resolves it (`sldprt.md` §2).
#[test]
fn mirror_padded_plane_record_selects_the_principal_plane() {
    let (mut history, mut lane) = pattern_fixture();
    let plane = |id: &str, source: &str| {
        let mut plane = history.features[0].clone();
        plane.id = id.into();
        plane.name = id.into();
        plane.source_id = Some(FeatureSource::try_from(source).expect("source identity"));
        plane.input_class = Some("moRefPlane_c".into());
        plane
    };
    let planes = [plane("front", "2"), plane("top", "3"), plane("right", "4")];
    history.features[1].input_class = Some("moMirrorPattern_c".into());
    history.features.splice(0..1, planes);
    let mut payload = b"moCompRefPlane_c".to_vec();
    payload.extend([0; 8]);
    payload.extend(2u32.to_le_bytes());
    payload.extend(0x4f96_6817_u32.to_le_bytes());
    payload.extend([0; 6]);
    payload.extend(3u16.to_le_bytes());
    payload.extend([0; 27]);
    payload.extend(1.0f64.to_le_bytes());
    payload.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x68,
    ]);
    payload.extend([0; 4]);
    lane.native_payload = payload.into();
    let histories = [history];
    let lanes = [lane];
    let nodes = crate::design_read::nodes::read(
        &histories,
        &crate::resolved_features::datums::Datums::default(),
        &[],
    )
    .expect("synthetic history");
    let patterns =
        crate::resolved_features::patterns::pattern_operands(&nodes, &histories, &lanes, None)
            .expect("pattern operands");
    assert_eq!(
        patterns["pattern-native"].plane_sources,
        [&histories[0].features[0]]
    );
}

fn mirror_plane_record(
    unit_prefix: &[u8],
    fid: u32,
    sentinel_words: usize,
    tail_pad: &[u8],
    frame_flag: u8,
    scale: f64,
    trailer_nonzero: bool,
) -> Vec<u8> {
    let mut bytes = unit_prefix.to_vec();
    bytes.extend_from_slice(&fid.to_le_bytes()); // m3 - 38
    bytes.extend_from_slice(&0x1234_u32.to_le_bytes()); // m3 - 34: ts
    bytes.extend_from_slice(&[0u8; 2]); // m3 - 30..m3 - 28
    bytes.extend_from_slice(&2_u32.to_le_bytes()); // m3 - 28: sel <= 3
    bytes.extend_from_slice(&1_u32.to_le_bytes()); // m3 - 24: == 1
    bytes.extend_from_slice(&[0u8; 12]); // m3 - 20..m3 - 8
    bytes.extend_from_slice(&2_u32.to_le_bytes()); // m3 - 8: may exceed 1
    bytes.extend_from_slice(&[0u8; 4]); // m3 - 4 == 0
    for _ in 0..sentinel_words {
        bytes.extend_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    bytes.extend_from_slice(&2_u32.to_le_bytes()); // word <= 2
    bytes.extend_from_slice(&1_u32.to_le_bytes()); // ver
    bytes.extend_from_slice(tail_pad);
    // 4 box + 3 origin + 3 unit normal
    for value in [0.0_f64; 7] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [1.0_f64, 0.0, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(frame_flag);
    let transform_floats = if frame_flag == 1 { 12 } else { 3 };
    for value in std::iter::repeat_n(0.0_f64, transform_floats) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&scale.to_le_bytes());
    let mut trailer = [0u8; 21];
    if trailer_nonzero {
        trailer[0] = 1;
    }
    bytes.extend_from_slice(&trailer);
    bytes
}

#[test]
fn mirror_embedded_plane_source_resolves_across_unit_component_variants() {
    let v9_prefix = [[2u8, 0].as_slice(), &[0u8; 41]].concat();
    let config0_prefix = [[2u8, 0].as_slice(), &[0u8; 37]].concat();
    let modern_prefix = [[2u8, 0].as_slice(), &[0u8; 41], &[0xffu8; 16], &[0u8; 16]].concat();
    let ff_pad = [&[0u8; 12][..], &[0xffu8; 4][..]].concat();

    for (input_class, kind, unit_prefix, sentinel_words, tail_pad, frame_flag) in [
        (
            Some("moRefPlane_c"),
            "Feature",
            v9_prefix.as_slice(),
            2usize,
            [].as_slice(),
            1_u8,
        ),
        (
            None,
            "Plane",
            v9_prefix.as_slice(),
            2usize,
            [].as_slice(),
            1_u8,
        ),
        (
            Some("moRefPlane_c"),
            "Feature",
            v9_prefix.as_slice(),
            2,
            &[0u8; 8][..],
            0_u8,
        ),
        (
            Some("moRefPlane_c"),
            "Feature",
            config0_prefix.as_slice(),
            2,
            &[0u8; 12][..],
            1_u8,
        ),
        (
            Some("moRefPlane_c"),
            "Feature",
            modern_prefix.as_slice(),
            2,
            ff_pad.as_slice(),
            1_u8,
        ),
        (
            Some("moRefPlane_c"),
            "Feature",
            modern_prefix.as_slice(),
            3,
            &[0u8; 16][..],
            1_u8,
        ),
        (
            Some("moRefPlane_c"),
            "Feature",
            modern_prefix.as_slice(),
            3,
            ff_pad.as_slice(),
            0_u8,
        ),
    ] {
        let (mut history, mut lane) = pattern_fixture();
        history.features[0].input_class = input_class.map(str::to_owned);
        history.features[0].kind = kind.into();
        history.features[1].input_class = Some("moMirrorPattern_c".into());
        lane.native_payload = mirror_plane_record(
            unit_prefix,
            10,
            sentinel_words,
            tail_pad,
            frame_flag,
            1.0,
            false,
        )
        .into();
        let histories = [history];
        let patterns = crate::resolved_features::patterns::pattern_operands(
            &[],
            &histories,
            std::slice::from_ref(&lane),
            None,
        )
        .expect("pattern operands");
        assert_eq!(
            patterns["pattern-native"].plane_sources,
            [&histories[0].features[0]]
        );
    }
}

#[test]
fn mirror_embedded_plane_source_rejects_malformed_or_conflicting_records() {
    let v9_prefix = [[2u8, 0].as_slice(), &[0u8; 41]].concat();
    let cases = [
        mirror_plane_record(&v9_prefix, 10, 2, &[], 1, 2.0, false),
        mirror_plane_record(&v9_prefix, 10, 2, &[], 1, 1.0, true),
        [
            mirror_plane_record(&v9_prefix, 10, 2, &[], 1, 1.0, false),
            mirror_plane_record(&v9_prefix, 11, 2, &[], 1, 1.0, false),
        ]
        .concat(),
    ];
    for payload in cases {
        let (mut history, mut lane) = pattern_fixture();
        history.features[0].input_class = Some("moRefPlane_c".into());
        history.features[1].input_class = Some("moMirrorPattern_c".into());
        lane.native_payload = payload.into();
        let histories = [history];
        let patterns = crate::resolved_features::patterns::pattern_operands(
            &[],
            &histories,
            std::slice::from_ref(&lane),
            None,
        )
        .expect("pattern operands");
        assert!(patterns["pattern-native"].plane_sources.is_empty());
    }
}
