//! Tests for the `projections` module.

use super::{variable_fillet_radius_groups, VariableFilletObjects};
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputClass, FeatureInputComponentPathEntry,
    FeatureInputEdgeSelection, FeatureInputLane, FeatureInputName,
};
use cadmpeg_ir::design::ids::FeatureId;
use std::collections::BTreeMap;

mod compact_selections;
mod patterns;

#[test]
fn variable_fillet_radii_join_control_vertices_to_edge_endpoints() {
    let signature = |serial: u32| {
        let mut value = [0u8; 12];
        value[..4].copy_from_slice(&[0x38, 0x80, 0x3b, 0]);
        value[4..8].copy_from_slice(&serial.to_le_bytes());
        value[8..].copy_from_slice(&(serial + 100).to_le_bytes());
        value
    };
    let first_vertex = signature(40);
    let second_vertex = signature(50);
    let mut payload = vec![0; 400];
    let class_name = "moVertDim_c";
    let class_offset = 60;
    payload[56..60].copy_from_slice(&[0x20, 0x81, 0x08, 0]);
    payload[class_offset..class_offset + 4].copy_from_slice(super::super::CLASS_MARKER);
    payload[class_offset + 4..class_offset + 6]
        .copy_from_slice(&u16::try_from(class_name.len()).unwrap().to_le_bytes());
    payload[class_offset + 6..class_offset + 6 + class_name.len()]
        .copy_from_slice(class_name.as_bytes());
    payload[class_offset + 6 + class_name.len()..class_offset + 8 + class_name.len()]
        .copy_from_slice(&0x87d3_u16.to_le_bytes());
    let write_control = |payload: &mut [u8], marker: usize, vertex: [u8; 12]| {
        payload[marker - 12..marker - 8].copy_from_slice(&3u32.to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[0, 2, 0, 0]);
        payload[marker..marker + 16]
            .copy_from_slice(&super::super::selections::COMPACT_EDGE_VECTOR_MARKER);
        let mut cursor = marker + 18;
        for (instance, type_signature, local_id) in [
            (0x8521_u16, signature(20), 7_u32),
            (0x8521_u16, signature(20), 6_u32),
            (0x8083_u16, vertex, 1_u32),
        ] {
            payload[cursor..cursor + 2].copy_from_slice(&instance.to_le_bytes());
            payload[cursor + 4..cursor + 16].copy_from_slice(&type_signature);
            payload[cursor + 16..cursor + 20].copy_from_slice(&local_id.to_le_bytes());
            cursor += 20;
        }
    };
    write_control(&mut payload, 130, first_vertex);
    write_control(&mut payload, 240, second_vertex);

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
            (cadmpeg_core::nonblank_literal!("D0"), "R2mm".into()),
            (cadmpeg_core::nonblank_literal!("D01"), "R3mm".into()),
        ]),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let mut next = feature.clone();
    next.id = "next".into();
    next.source_id = FeatureSource::from_value(11);
    next.ordinal = 1;
    next.name = "Next".into();
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature, next],
    };
    let name = |id: &str, offset, object_id, value: &str| FeatureInputName {
        id: id.into(),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        object_id: ObjectId::try_from(object_id).ok(),
        value: value.into(),
    };
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: vec![FeatureInputClass {
            id: "vertex-class".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: cadmpeg_core::decode::u64_from_index(class_offset),
            name: class_name.into(),
        }],
        names: vec![
            name("feature-name", 20, 10, "Variable fillet"),
            name("d0-name", 100, 100, "D0"),
            name("d01-name", 210, 101, "D01"),
            name("next-name", 350, 11, "Next"),
        ],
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
    let endpoint = |type_signature| {
        vec![FeatureInputComponentPathEntry {
            instance: Some(0x8083),
            type_signature,
            local_id: Some(1),
        }]
    };
    let selection = FeatureInputEdgeSelection {
        id: "edge".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 80,
        object_name_ref: "feature-name".into(),
        feature_ref: "variable".into(),
        local_edge_ids: vec![7, 6, 1, 0],
        components: Vec::new(),
        references: vec![
            endpoint(first_vertex.into()),
            endpoint(second_vertex.into()),
        ],
        producer_feature_refs: Vec::new(),
        terminal_feature_ref: None,
        mark_reference: false,
    };

    let groups = variable_fillet_radius_groups(
        "variable",
        &VariableFilletObjects::new(std::slice::from_ref(&history), std::slice::from_ref(&lane)),
        &[&selection],
        None,
    )
    .expect("vertex join");
    assert_eq!(
        groups[0].stations[0].vertex,
        Some(selection.references[0].clone())
    );
    assert_eq!(
        groups[0].stations[1].vertex,
        Some(selection.references[1].clone())
    );
    assert!(matches!(
        groups.as_slice(),
        [super::RadiusSelectionGroup { stations, selections }]
            if matches!(stations.as_slice(), [first, second]
            if first.position == 0.0
            && second.position == 1.0
            && first.radius.get() == 2.0
            && second.radius.get() == 3.0) && selections.len() == 1
    ));
    let mut reversed = selection.clone();
    reversed.references.reverse();
    let reversed_groups = variable_fillet_radius_groups(
        "variable",
        &VariableFilletObjects::new(std::slice::from_ref(&history), std::slice::from_ref(&lane)),
        &[&reversed],
        None,
    )
    .expect("reversed vertex join");
    assert_eq!(reversed_groups[0].stations[0].radius.get(), 3.0);
    assert_eq!(
        reversed_groups[0].stations[0].vertex,
        Some(selection.references[1].clone())
    );
}

#[test]
fn variable_fillet_legacy_edge_controls_apply_one_profile_to_endpointless_edges() {
    let signature = |serial: u32| {
        let mut value = [0u8; 12];
        value[..4].copy_from_slice(&[0x38, 0x80, 0x3b, 0]);
        value[4..8].copy_from_slice(&serial.to_le_bytes());
        value[8..].copy_from_slice(&(serial + 100).to_le_bytes());
        value
    };
    let mut payload = vec![0; 400];
    let class_name = "moEdgeDim_c";
    let class_offset = 60;
    payload[56..60].copy_from_slice(&[0x20, 0x81, 0x08, 0]);
    payload[class_offset..class_offset + 4].copy_from_slice(super::super::CLASS_MARKER);
    payload[class_offset + 4..class_offset + 6]
        .copy_from_slice(&u16::try_from(class_name.len()).unwrap().to_le_bytes());
    payload[class_offset + 6..class_offset + 6 + class_name.len()]
        .copy_from_slice(class_name.as_bytes());
    payload[class_offset + 6 + class_name.len()..class_offset + 8 + class_name.len()]
        .copy_from_slice(&0x87d3_u16.to_le_bytes());
    let write_control = |payload: &mut [u8], marker: usize, edge_ids: &[u32]| {
        payload[marker - 12..marker - 8]
            .copy_from_slice(&u32::try_from(edge_ids.len()).unwrap().to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[0, 2, 0, 0]);
        payload[marker..marker + 16]
            .copy_from_slice(&super::super::selections::COMPACT_EDGE_VECTOR_MARKER);
        let mut cursor = marker + 18;
        for local_id in edge_ids {
            payload[cursor..cursor + 2].copy_from_slice(&0x81a5_u16.to_le_bytes());
            payload[cursor + 4..cursor + 16].copy_from_slice(&signature(20));
            payload[cursor + 16..cursor + 20].copy_from_slice(&local_id.to_le_bytes());
            cursor += 20;
        }
    };
    write_control(&mut payload, 130, &[28, 29, 33]);
    write_control(&mut payload, 240, &[28, 29, 4]);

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
            (cadmpeg_core::nonblank_literal!("D0"), "R2mm".into()),
            (cadmpeg_core::nonblank_literal!("D1"), "R3mm".into()),
        ]),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let mut next = feature.clone();
    next.id = "next".into();
    next.source_id = FeatureSource::from_value(11);
    next.ordinal = 1;
    next.name = "Next".into();
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature, next],
    };
    let name = |id: &str, offset, object_id, value: &str| FeatureInputName {
        id: id.into(),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        object_id: ObjectId::try_from(object_id).ok(),
        value: value.into(),
    };
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: vec![FeatureInputClass {
            id: "edge-class".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: cadmpeg_core::decode::u64_from_index(class_offset),
            name: class_name.into(),
        }],
        names: vec![
            name("feature-name", 20, 10, "Variable fillet"),
            name("d0-name", 100, u32::MAX, "D0"),
            name("d1-name", 210, u32::MAX, "D1"),
            name("next-name", 350, 11, "Next"),
        ],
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
    let edge_reference = |local_id| {
        vec![FeatureInputComponentPathEntry {
            instance: Some(0x81a5),
            type_signature: signature(20).into(),
            local_id: Some(local_id),
        }]
    };
    let selection = FeatureInputEdgeSelection {
        id: "edge".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 80,
        object_name_ref: "feature-name".into(),
        feature_ref: "variable".into(),
        local_edge_ids: vec![28, 29, 33, 4],
        components: Vec::new(),
        references: vec![
            edge_reference(28),
            edge_reference(29),
            edge_reference(33),
            edge_reference(4),
        ],
        producer_feature_refs: Vec::new(),
        terminal_feature_ref: None,
        mark_reference: false,
    };

    let groups = variable_fillet_radius_groups(
        "variable",
        &VariableFilletObjects::new(&[history], &[lane]),
        &[&selection],
        None,
    )
    .expect("legacy edge-control join");
    assert!(matches!(
        groups.as_slice(),
        [super::RadiusSelectionGroup { stations, selections }]
            if matches!(stations.as_slice(), [first, second]
            if first.position == 0.0
            && second.position == 1.0
            && first.radius.get() == 2.0
            && second.radius.get() == 3.0) && selections.len() == 1
    ));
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
fn the_radii_of_a_chain_have_places_only_at_its_two_ends() {
    let radii = |count: usize| {
        let radius = cadmpeg_ir::scalar::PositiveLength::new(2.0).unwrap();
        (0..count)
            .map(|index| (index, format!("D{index}"), radius))
            .collect()
    };
    let places = super::ordered_stations(radii(2))
        .unwrap()
        .iter()
        .map(|station| station.position)
        .collect::<Vec<_>>();
    assert_eq!(places, [0.0, 1.0]);
    assert!(super::ordered_stations(radii(3)).is_none());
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
        FeatureId::mint("synthetic:test:id#owner-a").unwrap(),
        FeatureId::mint("synthetic:test:id#owner-b").unwrap(),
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

#[test]
fn a_roster_control_states_the_radius_of_the_final_endpoint_it_keeps() {
    let signature: [u8; 12] = [0x38, 0x80, 0x3b, 0, 20, 0, 0, 0, 100, 0, 0, 0];
    let reference = |instance: u16, local_id: u32| {
        vec![FeatureInputComponentPathEntry {
            instance: Some(instance),
            type_signature: signature.into(),
            local_id: Some(local_id),
        }]
    };
    let edges = [reference(0x810b, 3), reference(0x810b, 2)];
    let ends = [reference(0x8102, 1), reference(0x8102, 0)];
    let selection = FeatureInputEdgeSelection {
        id: "edge".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 80,
        object_name_ref: "feature-name".into(),
        feature_ref: "variable".into(),
        local_edge_ids: vec![3, 2, 1, 0],
        components: Vec::new(),
        references: edges.iter().chain(&ends).cloned().collect(),
        producer_feature_refs: Vec::new(),
        terminal_feature_ref: None,
        mark_reference: true,
    };
    let feature = Feature {
        id: "variable".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(10),
        ordinal: 0,
        name: "Variable fillet".into(),
        kind: "Variabler Verrundungsradius".into(),
        input_class: Some("VarFillet_c".into()),
        suppressed: false,
        parameters: BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("D0"), "R2mm".into()),
            (cadmpeg_core::nonblank_literal!("D01"), "R3mm".into()),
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
    let groups = |controls: [[&Vec<FeatureInputComponentPathEntry>; 3]; 2]| {
        let mut payload = vec![0; 400];
        let class_name = "moVertDim_c";
        let class_offset = 60;
        payload[56..60].copy_from_slice(&[0x20, 0x81, 0x08, 0]);
        payload[class_offset..class_offset + 4].copy_from_slice(super::super::CLASS_MARKER);
        payload[class_offset + 4..class_offset + 6]
            .copy_from_slice(&u16::try_from(class_name.len()).unwrap().to_le_bytes());
        payload[class_offset + 6..class_offset + 6 + class_name.len()]
            .copy_from_slice(class_name.as_bytes());
        payload[class_offset + 6 + class_name.len()..class_offset + 8 + class_name.len()]
            .copy_from_slice(&0x87d3_u16.to_le_bytes());
        for (marker, references) in [130, 240].into_iter().zip(controls) {
            payload[marker - 12..marker - 8].copy_from_slice(&3u32.to_le_bytes());
            payload[marker - 8..marker - 4].copy_from_slice(&[0, 2, 0, 0]);
            payload[marker..marker + 16]
                .copy_from_slice(&super::super::selections::COMPACT_EDGE_VECTOR_MARKER);
            let mut cursor = marker + 18;
            for component in references.into_iter().flatten() {
                payload[cursor..cursor + 2]
                    .copy_from_slice(&component.instance.unwrap().to_le_bytes());
                payload[cursor + 4..cursor + 16].copy_from_slice(&signature);
                payload[cursor + 16..cursor + 20]
                    .copy_from_slice(&component.local_id.unwrap().to_le_bytes());
                cursor += 20;
            }
        }
        let name = |id: &str, offset, object_id, value: &str| FeatureInputName {
            id: id.into(),
            parent: "lane".into(),
            ordinal: 0,
            offset,
            object_id: ObjectId::try_from(object_id).ok(),
            value: value.into(),
        };
        let lane = FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: payload.into(),
            classes: vec![FeatureInputClass {
                id: "vertex-class".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: cadmpeg_core::decode::u64_from_index(class_offset),
                name: class_name.into(),
            }],
            names: vec![
                name("feature-name", 20, 10, "Variable fillet"),
                name("d0-name", 100, 100, "D0"),
                name("d01-name", 210, 101, "D01"),
            ],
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
        variable_fillet_radius_groups(
            "variable",
            &VariableFilletObjects::new(std::slice::from_ref(&history), &[lane]),
            &[&selection],
            None,
        )
        .expect("endpoint-less controls")
        .remove(0)
        .stations
        .into_iter()
        .map(|station| (station.radius.get(), station.vertex))
        .collect::<Vec<_>>()
    };
    let [first_edge, second_edge] = &edges;
    let [start, end] = &ends;

    assert_eq!(
        groups([
            [second_edge, first_edge, end],
            [start, first_edge, second_edge],
        ]),
        [(3.0, Some(start.clone())), (2.0, Some(end.clone()))]
    );
    // A control that omits an earlier reference establishes no endpoint pair.
    assert_eq!(
        groups([[second_edge, first_edge, end], [start, end, second_edge]]),
        [(2.0, None), (3.0, None)]
    );
}
