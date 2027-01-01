// SPDX-License-Identifier: Apache-2.0
//! The status record of a selection and the records that it references.

use super::streams_fixture::design_metastream;
use super::zip_fixture::{design_stream_archive, with_scan};
use super::{indexed_header, optional_reference};
use crate::design::decode::operands::lost_references::LostReferences;
use cadmpeg_test_support::bytes::push_lp;

pub(crate) const STATUS_TYPE: (&str, u32) = ("5FBE538E-139B-46D4-BCAF-CC796D1E1F78", 0);
pub(crate) const REFERENCE_TYPE: (&str, u32) = ("1ABFB679-C79B-4F24-AD6C-215A7DCE1AC4", 0);

/// The payload of a status record that references `targets`, in the typed
/// spelling where `type_guid` is stated.
pub(crate) fn status_payload(targets: &[u32], type_guid: Option<&str>) -> Vec<u8> {
    let mut payload = vec![0; 9];
    payload.push(1);
    payload.extend_from_slice(&0_u32.to_le_bytes());
    let count = u32::try_from(targets.len()).expect("reference count");
    payload.extend_from_slice(&count.to_le_bytes());
    for target in targets {
        optional_reference(&mut payload, u64::from(*target), type_guid);
    }
    let word: u32 = if targets.is_empty() { 0 } else { 3 };
    payload.extend_from_slice(&word.to_le_bytes());
    payload
}

pub(crate) fn marker_payload(marker: &str) -> Vec<u8> {
    let mut payload = vec![0; 14];
    push_lp(&mut payload, marker);
    payload
}

/// The lost references of the Design stream `stream`, in which the selection
/// `record` has a lost reference with `marker`.
pub(crate) fn lost_selection(stream: &str, record: u32, marker: &str) -> LostReferences {
    let mut bulk = Vec::new();
    indexed_header(&mut bulk, *b"301", record);
    bulk.extend_from_slice(&[0; 10]);
    indexed_header(&mut bulk, *b"304", record + 2);
    bulk.extend_from_slice(&status_payload(&[record + 3], None));
    indexed_header(&mut bulk, *b"305", record + 3);
    bulk.extend_from_slice(&marker_payload(marker));
    indexed_header(&mut bulk, *b"306", record + 4);
    let entry = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let archive = design_stream_archive(entry, &bulk, &design_metastream(&[]));
    let read = with_scan(&archive, |scan| LostReferences::read(scan).unwrap());
    let mut lost = LostReferences::default();
    lost.merge_mapped(read, |_| stream.to_owned());
    lost
}
