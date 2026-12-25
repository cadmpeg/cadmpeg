//! Tests for the `projections` module.

use super::{variable_fillet_radius_groups, VariableFilletObjects};
use crate::records::FeatureSource;
use crate::records::{
    Feature, FeatureHistory, FeatureInputComponentPathEntry, FeatureInputEdgeSelection,
};
use cadmpeg_ir::design::ids::FeatureId;
use std::collections::BTreeMap;

mod compact_selections;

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
