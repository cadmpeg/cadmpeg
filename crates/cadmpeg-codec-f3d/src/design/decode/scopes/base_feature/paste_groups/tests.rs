// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{u64_from_index, View};
use std::collections::HashMap;

use super::group_sources;
use crate::design::decode::body_consumers::OPERAND_GROUP_TYPE_GUID;
use crate::design::test_support::{design_type, primary_record};
use crate::metastream::MetaStream;
use crate::records::feature::base_feature::DesignPasteSource;
use crate::records::presentation::BROWSER_NODE_TYPE_GUID;
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};

const SELECTION: &str = "9716F783-676D-42E0-93F9-EBF273E7C035";
const SELECTION_BASE: &str = "6144EA59-3ACA-4172-9F14-A6531E94D69B";
const NODE_GUID: &str = "11111111-2222-3333-4444-555555555555";
/// Bytes of an indexed header and the ten zero bytes after it.
const PREFIX: usize = 21;

/// The whole-body selection 17 of the browser nodes `selected`, the browser
/// node 30 of body 50, and the operand group 40 of `members`; and the offset
/// of the node's GUID.
fn stream(selected: &[u32], members: &[u32]) -> (Vec<u8>, MetaStream, usize) {
    let (mut bytes, selection) =
        crate::test_support::body_reference_tail_fixture::frame(false, 9, 0);
    // The fixture ends with the count of its second run, one reference, and
    // the trailing word.
    bytes.truncate(selection.member_end - 4 - 11 - 4);
    bytes.extend_from_slice(&u32::try_from(selected.len()).unwrap().to_le_bytes());
    for node in selected {
        push_marked_reference(&mut bytes, *node);
    }
    bytes.extend_from_slice(&9u32.to_le_bytes());
    let node_at = bytes.len();
    indexed_header(&mut bytes, *b"257", 30);
    bytes.extend_from_slice(&[0; 10]);
    lp_utf16(&mut bytes, NODE_GUID);
    bytes.extend_from_slice(&[0, 0]);
    push_marked_reference(&mut bytes, 50);
    push_marked_reference(&mut bytes, 60);
    let group_at = bytes.len();
    indexed_header(&mut bytes, *b"258", 40);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
    for member in members {
        push_marked_reference(&mut bytes, *member);
    }
    let meta = MetaStream {
        types: vec![
            design_type(SELECTION, Some(SELECTION_BASE), 1, "Fusion", vec![17]),
            design_type(BROWSER_NODE_TYPE_GUID, None, 2, "Fusion", vec![30]),
            design_type(OPERAND_GROUP_TYPE_GUID, None, 1, "Fusion", vec![40]),
        ],
        records: vec![
            primary_record(17, 0),
            primary_record(30, node_at),
            primary_record(40, group_at),
        ],
        secondary_records: Vec::new(),
    };
    (bytes, meta, node_at + PREFIX + size_of::<u32>())
}

fn sources(bytes: &[u8], meta: &MetaStream) -> HashMap<u64, DesignPasteSource> {
    group_sources(View::over_retained(bytes), meta).unwrap()
}

#[test]
fn a_group_of_one_selection_names_the_body_of_the_selected_node() {
    let (bytes, meta, guid_at) = stream(&[30], &[17]);
    assert_eq!(
        sources(&bytes, &meta),
        HashMap::from([(
            40,
            DesignPasteSource {
                entity_suffix: 50,
                node_guid_offset: u64_from_index(guid_at),
            }
        )])
    );
}

#[test]
fn a_group_without_one_selected_node_names_no_body() {
    // No member, two members, a member that is no selection, a selection of no
    // node, of two nodes, and of a record that is no browser node.
    for (selected, members) in [
        (&[30][..], &[][..]),
        (&[30][..], &[17, 17][..]),
        (&[30][..], &[30][..]),
        (&[][..], &[17][..]),
        (&[30, 30][..], &[17][..]),
        (&[40][..], &[17][..]),
    ] {
        let (bytes, meta, _) = stream(selected, members);
        assert!(
            sources(&bytes, &meta).is_empty(),
            "{selected:?} {members:?}"
        );
    }
}

#[test]
fn a_group_with_a_nonzero_header_run_names_no_body() {
    let (bytes, meta, _) = stream(&[30], &[17]);
    let group_at = usize::try_from(meta.records[2].bulk_offset).unwrap();
    for at in [11, 18] {
        let mut other = bytes.clone();
        other[group_at + at] = 1;
        assert!(sources(&other, &meta).is_empty(), "{at}");
    }
}
