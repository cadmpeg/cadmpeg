use super::losses::replace_frame;
use super::*;
use crate::design::decode::mesh::frames::{is_component_aggregate, received_body, ReceivedBody};
use crate::design::decode::mesh::{
    mesh_body_frame_losses, mesh_owner_frame_losses, mesh_word_losses,
};
use crate::records::mesh::{DesignMeshBodyWords, DesignMeshFeature};
use cadmpeg_core::serde_erase::json;

const INSTANCE: &str = "11111111-2222-4333-8444-555555555555";
const LIBRARY: &str = "C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C";

/// The settled body frame with the references of the synthetic body `old`.
/// With `compact`, both matrices are the identity.
fn body_frame(old: &[u8], ordinal: u32, listed: bool, compact: bool) -> Vec<u8> {
    let mut body = old[..mesh_body::BODY_WORD].to_vec();
    body.extend_from_slice(&ordinal.to_le_bytes());
    body.extend_from_slice(&[0, 0, 0, 0, 0, 1, u8::from(listed), 1]);
    body.extend_from_slice(&[0; 8]);
    for matrix in [mesh_body::FIRST_TRANSFORM, mesh_body::SECOND_TRANSFORM] {
        body.push(u8::from(compact));
        if !compact {
            body.extend_from_slice(&old[matrix..matrix + MATRIX_BYTES]);
        }
    }
    body.extend_from_slice(&1.0_f32.to_le_bytes());
    body.extend_from_slice(&[1, 1]);
    body.extend_from_slice(&[0; 9]);
    lp_utf16(&mut body, INSTANCE);
    lp_utf16(&mut body, LIBRARY);
    body.extend_from_slice(&[0; 4]);
    lp_utf16(&mut body, "PrismMaterial-018");
    body.extend_from_slice(
        &old[mesh_body::FEATURE_SCOPE_REFERENCE
            ..mesh_body::CONTAINER_GUID_REFERENCE + SAME_SEGMENT_REFERENCE_BYTES],
    );
    body.push(0);
    body.extend_from_slice(
        &old[mesh_body::SCENE_NODE_REFERENCE
            ..mesh_body::SCENE_NODE_REFERENCE + SAME_SEGMENT_REFERENCE_BYTES],
    );
    lp_utf16(&mut body, "Scan");
    body.extend_from_slice(&[0; 12]);
    body.extend_from_slice(&1.0_f32.to_le_bytes());
    body.extend_from_slice(&[1, 1]);
    body.extend_from_slice(&[0; 10]);
    lp_utf16(&mut body, INSTANCE);
    lp_utf16(&mut body, LIBRARY);
    body.extend_from_slice(&[0; 4]);
    lp_utf16(&mut body, "PrismMaterial-018_physmat_aspects:Prism-027");
    body.extend_from_slice(&[0; 4]);
    body.extend_from_slice(&1.0_f32.to_le_bytes());
    let record_index = u32::from_le_bytes(old[7..11].try_into().unwrap());
    push_indexed_header(&mut body, 271, record_index);
    body.extend_from_slice(&[0; 8]);
    body.extend_from_slice(&old[old.len() - SAME_SEGMENT_REFERENCE_BYTES..]);
    body
}

fn parse(graph: &SyntheticMeshGraph) -> DesignMeshFeature {
    let features = parse_mesh_design_records(
        &graph.bytes,
        &graph.meta,
        "Synthetic/BulkStream.dat",
        &mut no_texture_asset,
    )
    .expect("mesh graph");
    let [feature] = <[_; 1]>::try_from(features).expect("one mesh collection");
    let wire = json::to_value(&feature).unwrap();
    assert_eq!(
        json::from_value::<DesignMeshFeature>(wire).unwrap(),
        feature
    );
    feature
}

/// The received ordinals of the bodies of `feature`, listed bodies first.
fn ordinals(feature: &DesignMeshFeature) -> Vec<Option<u32>> {
    feature
        .all_bodies()
        .map(|body| match body.words {
            DesignMeshBodyWords::Received { ordinal } => Some(ordinal.get()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_received_body_states_its_ordinal_and_charges_no_loss() {
    for compact in [false, true] {
        let mut graph = synthetic_mesh_graph(false);
        replace_frame(&mut graph, MESH_BODY_TYPE_GUID, 104, |old| {
            body_frame(old, 1, true, compact)
        });
        let feature = parse(&graph);
        assert_eq!(ordinals(&feature), [Some(1)]);
        assert_eq!(
            feature.bodies()[0].placement.native_frame().is_some(),
            compact
        );
        let wire = json::to_value(&feature).unwrap();
        assert_eq!(
            wire["bodies"][0]["body_words"],
            cadmpeg_core::json!({"form": "received", "ordinal": 1})
        );
        let features = [feature];
        assert_eq!(mesh_word_losses(&features).count(), 0);
        assert_eq!(mesh_body_frame_losses(&features).count(), 0);
    }
}

#[test]
fn a_body_that_its_collection_contradicts_keeps_its_words() {
    // Each case is the ordinal and the listed byte of the two listed bodies.
    for (places, expected) in [
        ([(1, true), (2, true)], [Some(1), Some(2)]),
        ([(2, true), (1, true)], [Some(2), Some(1)]),
        ([(1, true), (1, true)], [None, None]),
        ([(1, true), (3, true)], [Some(1), None]),
        ([(0, true), (2, true)], [None, Some(2)]),
        ([(1, false), (2, true)], [None, Some(2)]),
    ] {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
        for (record, (ordinal, listed)) in [104, 117].into_iter().zip(places) {
            replace_frame(&mut graph, MESH_BODY_TYPE_GUID, record, |old| {
                body_frame(old, ordinal, listed, true)
            });
        }
        let feature = parse(&graph);
        assert_eq!(ordinals(&feature), expected, "{places:?}");
        let open = expected.iter().filter(|ordinal| ordinal.is_none()).count();
        let features = [feature];
        assert_eq!(mesh_word_losses(&features).count(), open, "{places:?}");
        assert_eq!(
            mesh_body_frame_losses(&features).count(),
            open,
            "{places:?}"
        );
    }
}

#[test]
fn a_body_that_its_collection_no_longer_lists_keeps_its_received_ordinal() {
    for (listed, expected) in [(false, [Some(1), Some(2)]), (true, [Some(1), None])] {
        let mut graph = super::collection::operation_body_graph();
        let start = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID).start;
        graph.bytes[start + mesh_collection::BODY_COUNT] = 2;
        replace_frame(&mut graph, MESH_BODY_TYPE_GUID, 104, |old| {
            body_frame(old, 1, true, false)
        });
        replace_frame(&mut graph, MESH_BODY_TYPE_GUID, 117, |old| {
            body_frame(old, 2, listed, false)
        });
        assert_eq!(ordinals(&parse(&graph)), expected);
    }
}

#[test]
fn a_flagged_collection_and_a_version_six_body_state_no_received_ordinal() {
    let mut flagged = synthetic_mesh_graph_with_collection(false, 1, CollectionForm::Flagged(0));
    let mut version_six = synthetic_mesh_graph(false);
    registered_type_mut(&mut version_six.meta, MESH_BODY_TYPE_GUID).version = 6;
    for graph in [&mut flagged, &mut version_six] {
        replace_frame(graph, MESH_BODY_TYPE_GUID, 104, |old| {
            body_frame(old, 1, true, true)
        });
        let features = [parse(graph)];
        assert_eq!(ordinals(&features[0]), [None]);
        assert_eq!(mesh_body_frame_losses(&features).count(), 1);
    }
}

/// `frame` with each byte of `fixed` changed.
fn changed<'a>(frame: &'a [u8], fixed: &'a [usize]) -> impl Iterator<Item = (usize, Vec<u8>)> + 'a {
    fixed.iter().map(|at| {
        let mut frame = frame.to_vec();
        frame[*at] ^= 2;
        (*at, frame)
    })
}

#[test]
fn a_received_body_is_read_to_the_end_of_its_frame() {
    let graph = synthetic_mesh_graph(false);
    let frame = sole_typed_frame(&graph, MESH_BODY_TYPE_GUID);
    let body = body_frame(&graph.bytes[frame.start..frame.end], 7, false, true);
    assert_eq!(
        received_body(&body),
        Some(ReceivedBody {
            ordinal: 7.try_into().unwrap(),
            listed: false,
        })
    );
    // The zero runs, the constant bytes, the matrix presence and the library.
    let at_end = body.len() - SAME_SEGMENT_REFERENCE_BYTES;
    let fixed = [
        11,
        20,
        25,
        29,
        30,
        31,
        32,
        33,
        40,
        41,
        42,
        46,
        47,
        49,
        57,
        138,
        at_end - 1,
        at_end - 8,
        at_end - 9,
        at_end - 20,
    ];
    for (at, body) in changed(&body, &fixed) {
        assert_eq!(received_body(&body), None, "byte {at}");
    }
    for end in 0..body.len() {
        assert_eq!(received_body(&body[..end]), None, "{end}");
    }
    assert_eq!(received_body(&[body.as_slice(), &[0]].concat()), None);
}

/// A component aggregate of a root component that names the collection 100.
/// `group` adds one property group of one entry.
fn aggregate(group: bool) -> Vec<u8> {
    let reference = |bytes: &mut Vec<u8>, count: u32| {
        for target in 0..count {
            push_reference(bytes, 200 + target);
        }
    };
    let mut bytes = Vec::new();
    push_indexed_header(&mut bytes, 268, 110);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&[1, 0, 0, 0, 0, 1]);
    bytes.extend_from_slice(&1.0_f32.to_le_bytes());
    reference(&mut bytes, 8);
    bytes.extend_from_slice(&u32::from(group).to_le_bytes());
    if group {
        lp_utf16(&mut bytes, "group");
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        lp_utf16(&mut bytes, "key");
        lp_utf16(&mut bytes, "value");
    }
    bytes.extend_from_slice(&300_u64.to_le_bytes());
    reference(&mut bytes, 3);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    lp_utf16(&mut bytes, "arrangementsContainer");
    push_reference(&mut bytes, 111);
    lp_utf16(&mut bytes, "netfabb.mesh_body");
    push_reference(&mut bytes, 100);
    reference(&mut bytes, 5);
    bytes.extend_from_slice(&[0; 7]);
    push_indexed_header(&mut bytes, 272, 110);
    bytes.extend_from_slice(&[0; 8]);
    reference(&mut bytes, 2);
    for _ in 0..4 {
        bytes.extend_from_slice(&(-1.0_f64).to_le_bytes());
    }
    reference(&mut bytes, 7);
    bytes.push(0);
    reference(&mut bytes, 4);
    bytes.extend_from_slice(&[0; 5]);
    for channel in [0.5_f32, 0.25, 0.75, 1.0] {
        bytes.extend_from_slice(&channel.to_le_bytes());
    }
    reference(&mut bytes, 1);
    lp_utf16(&mut bytes, INSTANCE);
    lp_utf16(&mut bytes, LIBRARY);
    bytes.extend_from_slice(&[0; 4]);
    lp_utf16(&mut bytes, "PrismMaterial-022");
    bytes.push(1);
    reference(&mut bytes, 1);
    lp_utf16(&mut bytes, "22222222-3333-4444-8555-666666666666");
    // A reference to another segment of this document.
    bytes.push(1);
    bytes.extend_from_slice(&10_u64.to_le_bytes());
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    reference(&mut bytes, 1);
    bytes.push(0);
    lp_utf16(&mut bytes, "33333333-4444-4555-8666-777777777777");
    lp_utf16(&mut bytes, "Part");
    bytes.push(0);
    reference(&mut bytes, 1);
    bytes
}

#[test]
fn a_collection_owner_that_is_a_component_aggregate_charges_no_loss() {
    for group in [false, true] {
        let owner = aggregate(group);
        assert!(is_component_aggregate(&owner));
        let mut graph = synthetic_mesh_graph(false);
        registered_type_mut(&mut graph.meta, MESH_COLLECTION_OWNER_TYPE_GUID).version = 23;
        replace_frame(&mut graph, MESH_COLLECTION_OWNER_TYPE_GUID, 110, |_| {
            owner.clone()
        });
        let features = [parse(&graph)];
        assert_eq!(
            features[0]
                .collection_owner
                .native_frame()
                .map(AsRef::as_ref),
            Some(owner.as_slice())
        );
        assert_eq!(mesh_owner_frame_losses(&features).count(), 0);
    }
}

#[test]
fn a_component_aggregate_is_read_to_the_end_of_its_frame() {
    let owner = aggregate(false);
    assert!(is_component_aggregate(&owner));
    let colour = owner
        .windows(4)
        .position(|bytes| bytes == 0.5_f32.to_le_bytes())
        .unwrap();
    let fixed = [11, 19, 25, 29, colour - 5, colour - 4, owner.len() - 12];
    for (at, owner) in changed(&owner, &fixed) {
        assert!(!is_component_aggregate(&owner), "byte {at}");
    }
    for end in 0..owner.len() {
        assert!(!is_component_aggregate(&owner[..end]), "{end}");
    }
    assert!(!is_component_aggregate(&[owner.as_slice(), &[0]].concat()));
}
