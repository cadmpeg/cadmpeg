// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::units::UnitVector3;

use super::{mirror_plane_tail_end, pattern_operands, PatternDirection};
use crate::records::{
    Feature, FeatureHistory, FeatureInputComponentPathEntry, FeatureInputGeneratedSurfaceIdentity,
    FeatureInputLane, FeatureInputName, FeatureSource, ObjectId,
};

const PATTERN: u32 = 10;

fn feature(source: u32, class: &str) -> Feature {
    Feature {
        id: format!("feature-{source}"),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source.to_string().as_str()).unwrap()),
        ordinal: 0,
        name: format!("Feature{source}"),
        kind: String::new(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

/// A generated-surface identity at `offset` whose path holds a component of
/// each of `sources` and ends at face `local` of the last.
fn identity(offset: u64, sources: &[u32], local: u32) -> FeatureInputGeneratedSurfaceIdentity {
    let component = |source: u32| {
        let mut signature = [0; 12];
        signature[4..8].copy_from_slice(&source.to_le_bytes());
        FeatureInputComponentPathEntry {
            instance: Some(0x8001),
            type_signature: signature.into(),
            local_id: Some(local),
        }
    };
    FeatureInputGeneratedSurfaceIdentity {
        id: format!("identity-{offset}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        type_prefix: [0; 4].into(),
        feature_source_id: sources.last().copied().unwrap().try_into().unwrap(),
        local_identity: local,
        components: sources.iter().copied().map(component).collect(),
    }
}

/// A part whose features of sources 5, 6, 7 and 8 precede the pattern of
/// class `class` at offset 250, and whose lane holds `payload` and
/// `identities`.
fn operands_of(
    class: &str,
    payload: Vec<u8>,
    identities: Vec<FeatureInputGeneratedSurfaceIdentity>,
    check: impl FnOnce(&super::PatternOperands<'_>),
) {
    let features = vec![
        feature(5, "moExtrusion_c"),
        feature(6, "moExtrusion_c"),
        feature(7, "moExtrusion_c"),
        feature(8, "moLPattern_c"),
        feature(PATTERN, class),
        feature(30, "moExtrusion_c"),
    ];
    let names = [
        (50, 5),
        (100, 6),
        (150, 7),
        (200, 8),
        (250, PATTERN),
        (700, 30),
    ]
    .into_iter()
    .map(|(offset, source): (u64, u32)| FeatureInputName {
        id: format!("name-{offset}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        value: format!("Feature{source}"),
        object_id: ObjectId::try_from(source).ok(),
    })
    .collect();
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features,
    };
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
        generated_surface_identities: identities,
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let operands =
        pattern_operands(std::slice::from_ref(&history), std::slice::from_ref(&lane)).unwrap();
    check(&operands["feature-10"]);
}

fn seed_sources(seeds: &[&Feature]) -> Vec<u32> {
    seeds
        .iter()
        .filter_map(|seed| seed.source_value())
        .collect()
}

/// Copies of faces of sources 6 and 5 and of the pattern of source 8, which
/// itself copies source 6, out of their stream order.
fn copies() -> Vec<FeatureInputGeneratedSurfaceIdentity> {
    vec![
        identity(900, &[PATTERN, 5], 1),
        identity(800, &[PATTERN, 8, 6], 2),
        identity(850, &[PATTERN, 6], 2),
        identity(950, &[8, 6], 2),
        identity(980, &[PATTERN, 7], 3),
    ]
}

#[test]
fn copy_identities_name_the_seeds_of_linear_and_mirror_patterns() {
    let mut copies = copies();
    // The last component of the copy of source 7 names another face.
    copies[4].local_identity = 4;
    for class in ["moLPattern_c", "moMirrorPattern_c"] {
        operands_of(class, vec![0; 1000], copies.clone(), |operands| {
            assert_eq!(seed_sources(&operands.copied_seeds), [8, 5]);
            assert!(operands.seeds.is_empty());
        });
    }
    operands_of("moMirrorSolid_c", vec![0; 1000], copies, |operands| {
        assert!(operands.copied_seeds.is_empty());
    });
}

const HANDLE: [u8; 4] = [0xc7, 0xcf, 0xff, 0xff];

fn line_block(direction: [f64; 3]) -> Vec<u8> {
    let mut bytes = HANDLE.repeat(2);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(11000_u32.to_le_bytes());
    bytes.extend([0; 8]);
    for value in [0.02, 0.0, 0.0, 0.0].into_iter().chain(direction) {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.push(0);
    bytes
}

#[test]
fn opposite_directions_on_one_line_stay_two_directions() {
    let mut payload = vec![0x11; 1000];
    let mut head = vec![0, 1, 0, 0, 0, 0, 0x10, 0x80, 0x11, 0x80, 0x05, 0x80];
    head.extend(2_u32.to_le_bytes());
    head.extend([0, 0, 0, 9, 0, 0, 0, 9, 0, 0, 0]);
    payload[260..260 + head.len()].copy_from_slice(&head);
    let block = line_block([1.0, 0.0, 0.0]);
    payload[320..320 + block.len()].copy_from_slice(&block);
    payload[420..420 + block.len()].copy_from_slice(&block);
    operands_of("moLPattern_c", payload, Vec::new(), |operands| {
        let direction = |reversed| PatternDirection {
            line: UnitVector3::X_AXIS,
            reversed: Some(reversed),
        };
        assert_eq!(operands.directions, [direction(false), direction(true)]);
    });
}

/// A mirror-plane block after its sentinel: the word and version, a box, an
/// origin and a unit normal, a flag byte with its three values, scale `1.0`
/// and 21 zero bytes.
fn plane_tail() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(11000_u32.to_le_bytes());
    for value in [0.0, 0.0, 0.1, 0.1, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.push(0);
    for value in [0.0, 0.0, 0.0, 1.0] {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.extend([0; 21]);
    bytes
}

#[test]
fn a_mirror_plane_block_ends_after_its_closing_zero_bytes() {
    let mut tail = plane_tail();
    let end = tail.len();
    tail.extend([0x22; 64]);
    assert_eq!(mirror_plane_tail_end(&tail), Some(end));
    tail[end - 1] = 1;
    assert_eq!(mirror_plane_tail_end(&tail), None);
}
