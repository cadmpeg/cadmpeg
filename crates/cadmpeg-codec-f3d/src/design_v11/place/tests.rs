// SPDX-License-Identifier: Apache-2.0

use super::super::body::tests::{occurrence, scope, Document};
use super::*;
use crate::records::feature::assembly_features::DesignPlacedOccurrences;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_ir::ids::OccurrenceId;

fn placing(kind: DesignFeatureKind, keys: &[&str], unjoined: &[u64]) -> DesignParameterScope {
    let mut scope = scope(kind);
    scope.placed_occurrences = Some(DesignPlacedOccurrences {
        occurrences: keys.iter().map(|key| occurrence(key)).collect(),
        unjoined: unjoined.to_vec(),
    });
    scope
}

fn kind(settings: &NativeOptions) -> &str {
    let Some(NativeOption::Text(Dimension::Literal(kind))) =
        settings.get(&cadmpeg_ir::codec_name!("f3d:item_kind"))
    else {
        panic!("expected the item kind")
    };
    kind.as_str()
}

fn set(operation: FeatureOperation) -> (Vec<OccurrenceId>, NativeOptions) {
    let FeatureOperation::PlaceSet(set) = operation else {
        panic!("expected a place set")
    };
    assert_eq!(kind(&set.source_settings), "DerivedInstance");
    (set.occurrences, set.native_options)
}

#[test]
fn a_joined_item_places_its_occurrence() {
    for (item, name) in [
        (DesignFeatureKind::ComponentInsert, "Component Insert"),
        (DesignFeatureKind::CopyPaste, "CopyPaste"),
        (DesignFeatureKind::DerivedInstance, "DerivedInstance"),
    ] {
        let stated = Document::new([placing(item, &["a"], &[])])
            .occurrences(&["a"])
            .stated();
        assert!(stated.complete());
        let FeatureOperation::Place(place) = stated.operation else {
            panic!("expected a place")
        };
        assert_eq!(place.occurrence, occurrence("a"));
        assert_eq!(kind(&place.source_settings), name);
        assert!(place.placement.is_none() && place.base.is_none());
    }
}

#[test]
fn a_cut_paste_retains_its_target_when_earlier_placement_is_unread() {
    use crate::records::feature::occurrence_transfer::{
        DesignOccurrenceTransferIntent, DesignOccurrenceTransferMode,
    };
    use crate::records::sketch_placement::SketchPlacementMatrix;
    let mut scope = placing(
        DesignFeatureKind::try_from("CutPaste".to_owned()).unwrap(),
        &["a"],
        &[],
    );
    scope.occurrence_transfer_intent = Some(DesignOccurrenceTransferIntent {
        mode: DesignOccurrenceTransferMode::Reparent,
        relation_record_index: Some(10),
        occurrence_record_index: Some(11),
        component_record_index: Some(12),
        source_owner_component_record_index: None,
        target_owner_component_record_index: Some(13),
        source_transform: None,
        target_transform: Some(SketchPlacementMatrix::IDENTITY),
    });
    let stated = Document::new([scope]).occurrences(&["a"]).stated();
    assert!(stated.lost("the transferred occurrence and earlier placement"));
    let FeatureOperation::Native { native_options, .. } = stated.operation else {
        panic!("expected native transfer")
    };
    assert_eq!(
        native_options.get(&cadmpeg_ir::codec_name!("f3d:mode")),
        Some(&NativeOption::Text(Dimension::Literal(
            cadmpeg_core::text::NonBlankString::new("reparent").unwrap()
        )))
    );
    assert_eq!(
        native_options.get(&cadmpeg_ir::codec_name!("f3d:target_owner")),
        Some(&NativeOption::Integer(Dimension::Literal(13)))
    );
    assert!(native_options.contains_key(&cadmpeg_ir::codec_name!("f3d:target_transform_cm")));
}

#[test]
fn several_joined_occurrences_are_one_set_in_stored_order() {
    let scope = placing(DesignFeatureKind::DerivedInstance, &["b", "a"], &[]);
    let stated = Document::new([scope]).occurrences(&["a", "b"]).stated();
    assert!(stated.complete());
    let (occurrences, options) = set(stated.operation);
    assert_eq!(occurrences, [occurrence("b"), occurrence("a")]);
    assert!(options.is_empty());
}

#[test]
fn a_partly_joined_set_keeps_the_records_that_join_no_occurrence() {
    let scope = placing(DesignFeatureKind::DerivedInstance, &["a"], &[40]);
    let stated = Document::new([scope]).occurrences(&["a"]).stated();
    let (occurrences, options) = set(stated.operation);
    assert_eq!(occurrences, [occurrence("a")]);
    assert_eq!(
        options.get(&cadmpeg_ir::codec_name!("f3d:insert_members")),
        Some(&NativeOption::List(vec![NativeOption::Integer(
            Dimension::Literal(40)
        )]))
    );
}

#[test]
fn an_unjoined_item_is_of_the_family_that_its_source_count_states() {
    for (unjoined, family) in [
        (&[][..], OperationFamily::Place),
        (&[40], OperationFamily::Place),
        (&[40, 41], OperationFamily::PlaceSet),
    ] {
        let scope = placing(DesignFeatureKind::DerivedInstance, &[], unjoined);
        assert_eq!(
            Document::new([scope]).stated().operation,
            FeatureOperation::unresolved(family)
        );
    }
}

#[test]
fn an_occurrence_that_no_spanned_definition_lists_is_no_member() {
    let scope = placing(DesignFeatureKind::DerivedInstance, &["a", "b"], &[]);
    let stated = Document::new([scope]).occurrences(&["b"]).stated();
    assert!(stated.marked && stated.lost("a placed component"));
    let FeatureOperation::Place(place) = stated.operation else {
        panic!("expected a place")
    };
    assert_eq!(place.occurrence, occurrence("b"));
    assert!(place.native_options.is_empty());

    let scope = placing(DesignFeatureKind::DerivedInstance, &["a", "b", "c"], &[]);
    let stated = Document::new([scope]).occurrences(&["b", "c"]).stated();
    assert!(stated.marked && stated.lost("a placed component"));
    let (occurrences, options) = set(stated.operation);
    assert_eq!(occurrences, [occurrence("b"), occurrence("c")]);
    assert!(options.is_empty());

    let scope = placing(DesignFeatureKind::DerivedInstance, &["a"], &[]);
    let stated = Document::new([scope]).stated();
    assert!(stated.lost("a placed component"));
    assert_eq!(
        stated.operation,
        FeatureOperation::unresolved(OperationFamily::Place)
    );
}
