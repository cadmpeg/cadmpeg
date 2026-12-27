// SPDX-License-Identifier: Apache-2.0
//! `Base Feature` frames that store no result body.

use super::super::base_feature::exact_base_feature_construction;
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureConstruction;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};

const SCOPE: u32 = 90;
const METADATA: u32 = 77;

/// The shifted zero-body frame, whose length is 243 bytes and the code units of
/// `kind`.
fn frame(kind: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"284", SCOPE);
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&[0; 15]);
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(METADATA).to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&[0; 12]);
    lp_utf16(&mut bytes, "11111111-2222-4333-8444-555555555555");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_marked_reference(&mut bytes, METADATA);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, kind);
    let tail = bytes.len();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.resize(tail + 78, 0);
    indexed_header(&mut bytes, *b"262", SCOPE);
    bytes
}

fn metadata_record(bytes: &[u8], kind: &str) -> Option<u32> {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#90",
        DesignFeatureKind::BaseFeature,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 243 + 2 * u64_from_index(kind.len());
            draft.paired_byte_offset = draft.frame_length;
            draft.reference_count_offset = 142;
            draft.reference_members = ReferenceRun::located(vec![Located {
                value: METADATA,
                offset: 147,
            }]);
            draft.kind_offset = 165;
            draft.feature_ordinal_offset = 165 + 2 * u64_from_index(kind.len());
        })
        .unwrap();
    let construction = exact_base_feature_construction(bytes, &scope)?;
    let DesignBaseFeatureConstruction::ResultBodies {
        metadata_record, ..
    } = construction
    else {
        panic!("no result body")
    };
    Some(metadata_record)
}

#[test]
fn a_zero_body_frame_of_any_kind_name_checks_its_metadata_reference() {
    for kind in ["Base Feature", "Basis-Feature"] {
        let bytes = frame(kind);
        assert_eq!(metadata_record(&bytes, kind), Some(METADATA), "{kind}");
        let mut flagged = bytes.clone();
        flagged[29] = 1;
        assert_eq!(
            metadata_record(&flagged, kind),
            Some(METADATA),
            "{kind}: flag"
        );
        for (at, value) in [
            (20, 0),
            (25, 1),
            (29, 2),
            (30, 1),
            (36, 0),
            (37, 78),
            (55, 1),
        ] {
            let mut damaged = bytes.clone();
            damaged[at] = value;
            assert_eq!(metadata_record(&damaged, kind), None, "{kind}: byte {at}");
        }
    }
}
