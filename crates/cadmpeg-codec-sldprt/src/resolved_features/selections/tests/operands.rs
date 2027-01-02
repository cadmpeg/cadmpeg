//! Selections that the operations of a lane store, and the losses for those it gives up.

use super::super::edge_owners::{records_with_named_edges, refused_selection_count};
use crate::layout::identity_reference_header::MARKER_VALUE;
use crate::records::{Feature, FeatureHistory, FeatureInputLane, FeatureSource, ObjectId};
use crate::resolved_features::bindings::finalize_lane_bindings;
use crate::test_support::history::{bare_feature, history};
use crate::test_support::records::{feature_lane, input_name};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_test_support::bytes::push_fields;

const PRODUCER: u32 = 1;
const CONSUMER: u32 = 2;

fn vector(count: u32, role: u8, cells: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "00*8");
    bytes.extend(count.to_le_bytes());
    bytes.extend([0, role, 0, 0, 1, 0, 0, 0]);
    bytes.extend(MARKER_VALUE);
    bytes.extend([0, 0]);
    bytes.extend(cells);
    bytes
}

fn cell(source: u32, local: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "u16:0x8130 00 00 2a 81 2c 01");
    bytes.extend(source.to_le_bytes());
    bytes.extend(0x48d3_0124_u32.to_le_bytes());
    bytes.extend(local.to_le_bytes());
    bytes
}

fn stored_by(
    class: &str,
    vectors: &[Vec<u8>],
) -> (Vec<LossNote>, FeatureHistory, FeatureInputLane) {
    let feature = |id: &str, source: u32, ordinal: u32, class: &str| Feature {
        name: id.into(),
        source_id: FeatureSource::from_value(source),
        ordinal,
        input_class: Some(class.into()),
        ..bare_feature(id)
    };
    let history = history(vec![
        feature("producer", PRODUCER, 0, "moExtrusion_c"),
        feature("consumer", CONSUMER, 1, class),
    ]);
    let mut payload = vec![0; 40];
    payload.extend(vectors.concat());
    payload.extend([0; 64]);
    let name = |id: &str, ordinal, offset, object, value| crate::records::FeatureInputName {
        ordinal,
        object_id: ObjectId::from_value(object),
        ..input_name(id, "lane", offset, value)
    };
    let mut lane = FeatureInputLane {
        names: vec![
            name("producer-name", 0, 0, PRODUCER, "producer"),
            name("consumer-name", 1, 24, CONSUMER, "consumer"),
        ],
        ..feature_lane("lane", payload)
    };
    let notes = finalize_lane_bindings(
        std::slice::from_ref(&history),
        &mut lane,
        cadmpeg_ir::units::Tolerances::default().linear,
        crate::resolved_features::relation_records::NO_DIMENSION,
    )
    .unwrap();
    (notes, history, lane)
}

fn refused(history: &FeatureHistory, lane: &FeatureInputLane) -> usize {
    refused_selection_count(
        std::slice::from_ref(history),
        std::slice::from_ref(lane),
        None,
        &std::collections::HashSet::new(),
    )
}

#[test]
fn an_edge_vector_of_more_than_64_cells_is_read() {
    let cells = (1..=300).flat_map(|local| cell(PRODUCER, local));
    let (_, _, lane) = stored_by("Chamfer_c", &[vector(300, 2, &cells.collect::<Vec<_>>())]);
    let [selection] = lane.edge_selections.as_slice() else {
        panic!("one edge vector, not {:?}", lane.edge_selections);
    };
    assert_eq!(selection.local_edge_ids, (1..=300).collect::<Vec<_>>());
    assert_eq!(selection.components.len(), 300);
}

#[test]
fn an_edge_without_a_producer_beside_one_with_a_producer_is_a_loss() {
    let unknown = 9;
    let [known, other, own] =
        [PRODUCER, unknown, CONSUMER].map(|source| vector(1, 2, &cell(source, 7)));
    let (notes, _, lane) = stored_by("Chamfer_c", &[known.clone(), own]);
    assert_eq!(lane.edge_selections.len(), 1);
    assert_eq!(notes, []);
    let (notes, _, lane) = stored_by("Chamfer_c", &[known, other]);
    assert_eq!(lane.edge_selections.len(), 1);
    let [note] = notes.as_slice() else {
        panic!("one loss, not {notes:?}");
    };
    assert!(note.message.contains("1 edge selection"), "{note:?}");
}

#[test]
fn an_edge_path_with_two_readings_is_a_refused_owner() {
    let mut cells = cell(PRODUCER, 0);
    push_fields(
        &mut cells,
        "00*4 u16:0x8140 00 00 u16:0x8150 00 00 u32:3 u32:4 u32:9 00*4 u32:9 00*8",
    );
    let (_, history, lane) = stored_by("Chamfer_c", &[vector(2, 2, &cells)]);
    let [selection] = lane.edge_selections.as_slice() else {
        panic!("one edge vector, not {:?}", lane.edge_selections);
    };
    assert_eq!(selection.local_edge_ids, [0, 9]);
    assert!(selection.components.is_empty());
    assert_eq!(refused(&history, &lane), 1);
}

#[test]
fn a_shell_keeps_each_removed_face() {
    let faces = [7, 8].map(|local| vector(2, 3, &cell(PRODUCER, local)));
    let (notes, _, lane) = stored_by("moShell_c", &faces);
    let removed = lane.surface_selections.iter();
    let removed = removed.map(|face| face.components[0].local_id);
    assert_eq!(removed.collect::<Vec<_>>(), [Some(7), Some(8)]);
    assert_eq!(notes, []);
}

#[test]
fn faces_in_a_number_that_the_operation_does_not_take_are_a_loss() {
    let face = vector(2, 2, &cell(PRODUCER, 7));
    let (notes, _, lane) = stored_by("moPlanarSurface_c", &[face]);
    assert!(lane.surface_selections.is_empty());
    let [note] = notes.as_slice() else {
        panic!("one loss, not {notes:?}");
    };
    assert!(note.message.contains("1 face selection"), "{note:?}");
}

#[test]
fn a_record_whose_edges_the_design_names_refuses_no_owner() {
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::names::{NameKind, TopoName};
    use cadmpeg_ir::design::ops::dressup::{BlendControls, Chamfer, ChamferSet};
    use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};

    let record = "sldprt:history:feature#1:2";
    let maker = crate::history::project::neutral_feature_id("maker").unwrap();
    let named = PickTarget::Entity(TopoName::Generated {
        kind: NameKind::Edge,
        feature: maker,
        role: None,
        generator: None,
        index: None,
    });
    let native = PickTarget::Native { within: None };
    let edges = |targets: &[&PickTarget]| {
        let picks = targets.iter().map(|target| Picked::new((*target).clone()));
        Picks::Named(Members::new(picks.collect()).unwrap())
    };
    for (picks, stated) in [
        (edges(&[&named]), true),
        (edges(&[&named, &native]), false),
        (Picks::Named(Members::default()), false),
        (Picks::Unread, false),
    ] {
        let set = ChamferSet::new(Selection::new(Anchor::Input, picks));
        let chamfer = Chamfer {
            sets: vec![set],
            ..Chamfer::new(BlendControls::default())
        };
        let mut feature = Feature::new(
            crate::history::project::neutral_feature_id("chamfer").unwrap(),
            FeatureDefinition::new(FeatureOperation::Chamfer(Box::new(chamfer))),
        );
        feature.native_ref = Some(cadmpeg_ir::ids::Identity::new(record).unwrap());
        let features = [feature];
        let records = records_with_named_edges(&features);
        assert_eq!(records.contains(record), stated);
    }
}

#[test]
fn the_names_of_one_lane_answer_for_the_same_selection_of_another_lane() {
    let mut cells = cell(PRODUCER, 0);
    push_fields(
        &mut cells,
        "00*4 u16:0x8140 00 00 u16:0x8150 00 00 u32:3 u32:4 u32:9 00*4 u32:9 00*8",
    );
    let (_, history, lane) = stored_by("Chamfer_c", &[vector(2, 2, &cells)]);
    let record = lane.edge_selections[0].feature_ref.clone();
    let named = std::collections::HashSet::from([record.as_str()]);
    let of_slot = |slot: &str| FeatureInputLane {
        id: format!("lane-{slot}"),
        configuration: Some(slot.into()),
        ..lane.clone()
    };
    let count = |lanes: &[FeatureInputLane], active| {
        refused_selection_count(std::slice::from_ref(&history), lanes, active, &named)
    };
    assert_eq!(count(&[of_slot("0")], Some(0)), 0);
    let marker = usize::try_from(lane.edge_selections[0].offset).unwrap();
    let node = marker + 18;
    let with_byte = |at: usize, value: u8| {
        let mut lane = of_slot("0");
        lane.native_payload[at] = value;
        lane
    };
    // Each lane numbers the class of a node for itself.
    let other_tag = with_byte(node + 6, 0x2f);
    assert_eq!(count(&[other_tag, of_slot("1")], Some(1)), 0);
    let other_stamp = with_byte(node + 12, 0x25);
    assert_eq!(count(&[other_stamp, of_slot("1")], Some(1)), 1);
    let bare = FeatureInputLane {
        edge_selections: Vec::new(),
        ..of_slot("1")
    };
    assert_eq!(count(&[of_slot("0"), bare], Some(1)), 0);
}
