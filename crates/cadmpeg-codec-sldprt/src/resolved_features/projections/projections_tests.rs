//! Tests for the `projections` module.

use super::{variable_fillet_radius_groups, VariableFilletObjects};
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputComponentPathEntry, FeatureInputEdgeSelection,
    FeatureInputLane, FeatureInputName,
};
use crate::test_support::history::history;
use crate::test_support::put_class_declaration;
use crate::test_support::records::{feature_lane, history_feature, input_class, input_name};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

mod compact_selections;
mod parameter_scalars;

const CONTROL_CLASS_OFFSET: usize = 60;

fn signature(serial: u32) -> [u8; 12] {
    let mut value = [0u8; 12];
    value[..4].copy_from_slice(&[0x38, 0x80, 0x3b, 0]);
    value[4..8].copy_from_slice(&serial.to_le_bytes());
    value[8..].copy_from_slice(&(serial + 100).to_le_bytes());
    value
}

fn fillet_payload(class_name: &str) -> Vec<u8> {
    let mut payload = vec![0; CONTROL_CLASS_OFFSET - 4];
    payload.extend([0x20, 0x81, 0x08, 0]);
    put_class_declaration(&mut payload, 1, class_name);
    payload.extend(0x87d3_u16.to_le_bytes());
    payload.resize(400, 0);
    payload
}

fn write_control(payload: &mut [u8], marker: usize, entries: &[(u16, [u8; 12], u32)]) {
    payload[marker - 12..marker - 8]
        .copy_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    payload[marker - 8..marker - 4].copy_from_slice(&[0, 2, 0, 0]);
    payload[marker..marker + 16]
        .copy_from_slice(&crate::layout::identity_reference_header::MARKER_VALUE);
    let mut cursor = marker + 18;
    for &(instance, type_signature, local_id) in entries {
        payload[cursor..cursor + 2].copy_from_slice(&instance.to_le_bytes());
        payload[cursor + 4..cursor + 16].copy_from_slice(&type_signature);
        payload[cursor + 16..cursor + 20].copy_from_slice(&local_id.to_le_bytes());
        cursor += 20;
    }
}

fn fillet_history(second_radius: cadmpeg_core::text::NonBlankString) -> FeatureHistory {
    let feature = Feature {
        source_id: FeatureSource::from_value(10),
        parameters: BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("D0"), "R2mm".into()),
            (second_radius, "R3mm".into()),
        ]),
        ..history_feature(
            "variable",
            "Variable fillet",
            "VarFillet",
            Some("VarFillet_c"),
        )
    };
    let mut next = feature.clone();
    next.id = "next".into();
    next.source_id = FeatureSource::from_value(11);
    next.ordinal = 1;
    next.name = "Next".into();
    history(vec![feature, next])
}

fn object_name(id: &str, offset: u64, object_id: u32, value: &str) -> FeatureInputName {
    FeatureInputName {
        object_id: ObjectId::try_from(object_id).ok(),
        ..input_name(id, "lane", offset, value)
    }
}

fn fillet_lane(
    payload: Vec<u8>,
    class_id: &str,
    class_name: &str,
    [first_radius, second_radius]: [FeatureInputName; 2],
) -> FeatureInputLane {
    FeatureInputLane {
        classes: vec![input_class(
            class_id,
            "lane",
            cadmpeg_core::decode::u64_from_index(CONTROL_CLASS_OFFSET),
            class_name,
        )],
        names: vec![
            object_name("feature-name", 20, 10, "Variable fillet"),
            first_radius,
            second_radius,
            object_name("next-name", 350, 11, "Next"),
        ],
        ..feature_lane("lane", payload)
    }
}

fn fillet_selection(
    local_edge_ids: Vec<u32>,
    references: Vec<Vec<FeatureInputComponentPathEntry>>,
) -> FeatureInputEdgeSelection {
    FeatureInputEdgeSelection {
        id: "edge".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 80,
        object_name_ref: "feature-name".into(),
        feature_ref: "variable".into(),
        local_edge_ids,
        components: Vec::new(),
        references,
        producer_feature_refs: Vec::new(),
        terminal_feature_ref: None,
        mark_reference: false,
    }
}

#[test]
fn edges_of_equal_radii_keep_the_dimensions_of_their_own_vertices() {
    let names = ["D0", "D01", "D02", "D03"];
    let radii = ["R5mm", "R8mm", "R5mm", "R8mm"];
    let vertices = [40, 50, 60, 70].map(signature);
    let marker = |index: usize| 130 + 110 * index;
    let mut payload = fillet_payload("moVertDim_c");
    payload.resize(700, 0);
    for (index, vertex) in vertices.into_iter().enumerate() {
        let edge = (0x8521, signature(20));
        let entries = [
            (edge.0, edge.1, 7),
            (edge.0, edge.1, 6),
            (0x8083, vertex, 1),
        ];
        write_control(&mut payload, marker(index), &entries);
    }
    let mut history = fillet_history(cadmpeg_core::nonblank_literal!("D01"));
    for (name, radius) in names.into_iter().zip(radii) {
        let name = cadmpeg_core::text::NonBlankString::new(name).unwrap();
        history.features[0].parameters.insert(name, radius.into());
    }
    let mut lane = fillet_lane(
        payload,
        "vertex-class",
        "moVertDim_c",
        [
            object_name("d0-name", 100, 100, "D0"),
            object_name("d01-name", 210, 101, "D01"),
        ],
    );
    lane.names[3].offset = 600;
    lane.names
        .insert(3, object_name("d02-name", 320, 102, "D02"));
    lane.names
        .insert(4, object_name("d03-name", 430, 103, "D03"));
    let endpoint = |vertex: [u8; 12]| {
        vec![FeatureInputComponentPathEntry {
            instance: Some(0x8083),
            type_signature: vertex.into(),
            local_id: Some(1),
        }]
    };
    let edge = |ordinal: u32, ends: &[[u8; 12]]| FeatureInputEdgeSelection {
        ordinal,
        ..fillet_selection(vec![ordinal], ends.iter().copied().map(endpoint).collect())
    };
    let edges = [
        edge(0, &vertices[..2]),
        edge(1, &vertices[2..]),
        edge(2, &[]),
    ];
    let groups = variable_fillet_radius_groups(
        "variable",
        &VariableFilletObjects::new(std::slice::from_ref(&history), std::slice::from_ref(&lane)),
        &edges.iter().collect::<Vec<_>>(),
        None,
    )
    .expect("two edges with four controls");
    let read = groups.iter().map(|group| {
        let dimensions = group
            .stations
            .iter()
            .map(|station| station.dimension.as_deref());
        let edges = group.selections.iter().map(|edge| edge.ordinal);
        (dimensions.collect::<Vec<_>>(), edges.collect::<Vec<_>>())
    });
    assert_eq!(
        read.collect::<Vec<_>>(),
        [
            (vec![Some("D0"), Some("D01")], vec![0]),
            (vec![Some("D02"), Some("D03")], vec![1]),
            (vec![None, None], vec![2]),
        ]
    );
}

/// Two controls of one radius name one vertex, so nothing says which of the
/// two dimensions drives the edges that end there.
#[test]
fn two_dimensions_at_one_vertex_state_no_radius_groups() {
    let vertex = signature(40);
    let mut payload = fillet_payload("moVertDim_c");
    for marker in [130, 240] {
        let edge = (0x8521, signature(20));
        let entries = [
            (edge.0, edge.1, 7),
            (edge.0, edge.1, 6),
            (0x8083, vertex, 1),
        ];
        write_control(&mut payload, marker, &entries);
    }
    let mut history = fillet_history(cadmpeg_core::nonblank_literal!("D01"));
    let second = cadmpeg_core::nonblank_literal!("D01");
    history.features[0].parameters.insert(second, "R2mm".into());
    let lane = fillet_lane(
        payload,
        "vertex-class",
        "moVertDim_c",
        [
            object_name("d0-name", 100, 100, "D0"),
            object_name("d01-name", 210, 101, "D01"),
        ],
    );
    let end = || {
        vec![FeatureInputComponentPathEntry {
            instance: Some(0x8083),
            type_signature: vertex.into(),
            local_id: Some(1),
        }]
    };
    let edge = fillet_selection(vec![1], vec![end(), end()]);
    assert!(variable_fillet_radius_groups(
        "variable",
        &VariableFilletObjects::new(std::slice::from_ref(&history), std::slice::from_ref(&lane)),
        &[&edge],
        None,
    )
    .is_none());
}

#[test]
fn variable_fillet_two_control_roster_rejects_endpoint_collision() {
    let feature = Feature {
        id: "variable".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(10),
        ordinal: 0,
        name: "Variable fillet".into(),
        kind: "VarFillet".into(),
        input_class: Some("VarFillet_c".into()),
        suppressed: false,
        parameters: BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("D0"), "R50".into()),
            (cadmpeg_core::nonblank_literal!("D1"), "R4".into()),
        ]),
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
        features: vec![feature],
    };
    let component = |instance, local_id| FeatureInputComponentPathEntry {
        instance: Some(instance),
        type_signature: [0x38, 0x80, 0x3b, 0, 20, 0, 0, 0, 100, 0, 0, 0].into(),
        local_id: Some(local_id),
    };
    let selection = FeatureInputEdgeSelection {
        id: "edge".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 80,
        object_name_ref: "name".into(),
        feature_ref: "variable".into(),
        local_edge_ids: vec![28, 36, 4],
        components: Vec::new(),
        references: vec![
            vec![component(0x81a5, 28)],
            vec![component(0x81a5, 36)],
            vec![component(0x81a5, 4)],
        ],
        producer_feature_refs: Vec::new(),
        terminal_feature_ref: None,
        mark_reference: false,
    };

    let groups = variable_fillet_radius_groups(
        "variable",
        &VariableFilletObjects::new(std::slice::from_ref(&history), &[]),
        &[&selection],
        None,
    )
    .expect("endpoint-less two-control roster");
    assert!(matches!(
        groups.as_slice(),
        [super::RadiusSelectionGroup { stations, selections }]
            if matches!(stations.as_slice(), [first, second]
            if first.position == 0.0
            && second.position == 1.0
            && first.radius.get() == 50.0
            && second.radius.get() == 4.0) && selections.len() == 1
    ));

    let mut collision = selection;
    collision.references[0][0].instance = Some(0x8083);
    assert!(variable_fillet_radius_groups(
        "variable",
        &VariableFilletObjects::new(&[history], &[]),
        &[&collision],
        None,
    )
    .is_none());
}

#[test]
fn resumed_reference_name_search_matches_the_linear_search() {
    use super::{reference_name, ReferenceNames};
    use std::collections::HashSet;

    fn linear(
        taken: &HashSet<(FeatureId, String)>,
        owner: &FeatureId,
        source_name: &str,
        offset: u64,
    ) -> String {
        let mut candidate = reference_name(source_name, None, None);
        if taken.contains(&(owner.clone(), candidate.clone())) {
            candidate = reference_name(source_name, Some(offset), None);
            let mut suffix = 0;
            while taken.contains(&(owner.clone(), candidate.clone())) {
                suffix += 1;
                candidate = reference_name(source_name, Some(offset), Some(suffix));
            }
        }
        candidate
    }

    let mut state = 0x2545_f491_u64;
    let mut next = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % bound
    };
    let owners = [
        mint::<FeatureId>("synthetic:test:id#owner-a"),
        mint::<FeatureId>("synthetic:test:id#owner-b"),
    ];
    let mut names = ReferenceNames::default();
    let mut taken = HashSet::new();
    let mut suffixed = 0;
    for _ in 0..400 {
        let owner = &owners[usize::from(next(2) == 1)];
        let source_name = if next(2) == 0 { "D1" } else { "D2" };
        let offset = 10 * (1 + next(2));
        let name = if next(5) == 0 {
            reference_name(
                source_name,
                Some(offset),
                Some(1 + u32::try_from(next(6)).unwrap()),
            )
        } else {
            let expected = linear(&taken, owner, source_name, offset);
            assert_eq!(names.free(owner, source_name, offset).unwrap(), expected);
            suffixed += usize::from(expected.matches(':').count() == 2);
            if next(4) == 0 {
                continue;
            }
            expected
        };
        names.insert(owner, name.clone());
        taken.insert((owner.clone(), name));
    }
    assert!(suffixed > 0);
}

mod variable_fillet_objects;
