// SPDX-License-Identifier: Apache-2.0
//! Parameters of the features of a feature-tree node that is no timeline
//! member: the dimensions its own record lists, and the fields it does not.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;

use super::*;

/// A feature of a history record: a tree node of the class
/// `moDetailCabinet_c`, whose record lists no dimension.
fn node(name: &str, source: &str, ordinal: u32) -> Feature {
    Feature {
        id: format!("sldprt:history:feature#{name}"),
        parent: "sldprt:history:feature-history#1".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(crate::records::FeatureSource::try_from(source).expect("test source id")),
        ordinal,
        name: name.to_owned(),
        kind: "Annotations".into(),
        input_class: Some("moDetailCabinet_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

fn key(name: &str) -> NonBlankString {
    NonBlankString::new(name.to_owned()).expect("test parameter name")
}

fn histories(features: Vec<Feature>) -> Vec<FeatureHistory> {
    vec![FeatureHistory {
        id: "sldprt:history:feature-history#1".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features,
    }]
}

/// A key that the node's record does not list as a dimension is one of its own
/// fields: it states no parameter, and the record keeps its value. The decoder
/// writes such a key where it reads a field of a record, as it does for the
/// fields of a detail cabinet's tail.
#[test]
fn a_record_field_of_a_node_outside_the_timeline_states_no_parameter() {
    let mut cabinet = node("Annotations", "1", 0);
    cabinet
        .parameters
        .insert(key("detail_cabinet.word"), "274".into());
    cabinet
        .parameters
        .insert(key("detail_cabinet.first"), "1".into());
    let histories = histories(vec![cabinet]);
    let entries = Entries::new(&histories, &histories, &Timeline::default()).unwrap();
    let named = entries
        .outside
        .iter()
        .map(|outside| outside.id.as_str())
        .collect::<Vec<_>>();
    assert!(named.is_empty(), "{named:?}");
    assert_eq!(histories[0].features[0].parameters.len(), 2);
}

/// A dimension that the node's own record lists has no design owner: the
/// decoder states no design parameter for it and names it.
#[test]
fn a_dimension_the_node_lists_is_named() {
    let mut cabinet = node("Annotations", "1", 0);
    cabinet.content = vec![FeatureContent::Dimension("TXD1".into())];
    cabinet.parameters.insert(key("TXD1"), "7.5mm".into());
    cabinet
        .parameters
        .insert(key("detail_cabinet.word"), "274".into());
    let histories = histories(vec![cabinet]);
    let entries = Entries::new(&histories, &histories, &Timeline::default()).unwrap();
    let named = entries
        .outside
        .iter()
        .map(|outside| outside.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(named[0].ends_with(":0"), "{named:?}");
    assert!(entries.list.is_empty(), "{}", entries.list.len());
}

/// A dimension that the decoder read from another record is no field of the
/// node's record: the decoder states no design parameter for it and names it.
#[test]
fn a_dimension_read_from_another_record_is_named() {
    let cabinet = node("Annotations", "1", 0);
    let histories = histories(vec![cabinet]);
    let mut enriched = histories.clone();
    enriched[0].features[0]
        .parameters
        .insert(key("D2"), "4mm".into());
    let entries = Entries::new(&histories, &enriched, &Timeline::default()).unwrap();
    assert_eq!(entries.outside.len(), 1);
    assert!(entries.list.is_empty(), "{}", entries.list.len());
}
