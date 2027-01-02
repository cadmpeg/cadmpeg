// SPDX-License-Identifier: Apache-2.0
//! An Extrude profile whose selection uses the geometry that the design cached
//! for a lost face.

use std::io::Cursor;

use cadmpeg_ir::report::loss::LossKind;
use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, rows, wire};
use crate::test_support::indexed_header;
use crate::test_support::lost_reference_records::{marker_payload, status_payload};
use crate::test_support::zip_fixture::with_member;
use crate::F3dCodec;

const DESIGN: &[u8] = include_bytes!("../../../../corpus/f3d/extrude_face_low_neg.f3d");
const BULK_STREAM: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";
/// A record index above each one in the stream.
const MARKER: u32 = 9000;
const CODES: [F3dLossCode; 3] = [
    F3dLossCode::FeatureSelectionReferenceLost,
    F3dLossCode::FeatureProfileRegionUnresolved,
    F3dLossCode::FeatureExtrudeProfileCapAssumed,
];
const HEADER_LEN: usize = 11;
/// The length of a status record with an empty property list and no references.
const STATUS_LEN: usize = 33;

/// The profile pick of the second Extrude, and the codes of the losses that are
/// about a lost reference, a native profile, or a profile that the result shows.
fn profile_pick(bytes: &[u8]) -> (Value, Vec<LossKind>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the design");
    let ir = wire(result.ir());
    let extrude = operation(feature(&ir, "Extrude2"), "extrude");
    let [pick] = picks(&extrude["profile"]) else {
        panic!("one profile pick: {extrude}");
    };
    let codes = CODES.map(F3dLossCode::kind);
    let losses = result.report().losses.iter().map(|loss| loss.code.clone());
    (
        pick.clone(),
        losses.filter(|code| codes.contains(code)).collect(),
    )
}

/// The design whose status record of the selection `record` names a record that
/// stores `marker`.
fn with_lost_selection(record: u32, marker: &str) -> Vec<u8> {
    let index = (record + 2).to_le_bytes();
    with_member(DESIGN, BULK_STREAM, |payload| {
        let found = payload
            .windows(HEADER_LEN)
            .enumerate()
            .filter(|(_, window)| {
                window[..4] == [3, 0, 0, 0]
                    && window[4..7].iter().all(u8::is_ascii_digit)
                    && window[7..] == index
            })
            .map(|(at, _)| at)
            .collect::<Vec<_>>();
        let [at] = found[..] else {
            panic!("one status record: {found:?}");
        };
        let mut bytes = payload.to_vec();
        bytes.splice(
            at + HEADER_LEN..at + STATUS_LEN,
            status_payload(&[MARKER], None),
        );
        indexed_header(&mut bytes, *b"305", MARKER);
        bytes.extend_from_slice(&marker_payload(marker));
        indexed_header(&mut bytes, *b"306", MARKER + 1);
        bytes
    })
}

#[test]
fn a_profile_face_that_the_design_cached_is_no_face_of_the_preceding_body() {
    let (found, losses) = profile_pick(DESIGN);
    assert_eq!(rows(&found["resolved"]).len(), 1, "{found}");
    assert!(found["witness"].is_object(), "{found}");
    assert!(losses.is_empty(), "{losses:?}");
    let [record] = rows(&found["native"]["value"]["value"]) else {
        panic!("one record: {found}");
    };
    let record = u32::try_from(record.as_u64().expect("a record index")).expect("a u32");

    let (kept, losses) = profile_pick(&with_lost_selection(record, "FACE_REFERENCE_LOST"));
    assert_eq!(kept, found);
    assert!(losses.is_empty(), "{losses:?}");

    let cached = with_lost_selection(record, "ENTITY_REFERENCE_LOST_USE_CACHE");
    let (cached, losses) = profile_pick(&cached);
    assert_eq!(cached["target"]["kind"], "sketch_region", "{cached}");
    let region = &cached["target"]["value"]["region"];
    assert!(rows(&region["holes"]).is_empty(), "{cached}");
    assert!(cached["resolved"].is_null(), "{cached}");
    assert!(cached["witness"].is_null(), "{cached}");
    assert_eq!(
        losses,
        [F3dLossCode::FeatureExtrudeProfileCapAssumed.kind()]
    );
}
