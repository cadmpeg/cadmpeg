// SPDX-License-Identifier: Apache-2.0
//! The loss of a pick whose selection lost its reference, in a document alone
//! and in a member of an archive.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::hem_fixture::{f3d_with_hem_and_records, Hem, EDGE_MEMBER};
use crate::test_support::lost_reference_records::{
    marker_payload, status_payload, REFERENCE_TYPE, STATUS_TYPE,
};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

const STATUS: u32 = EDGE_MEMBER + 2;
const MARKER: u32 = EDGE_MEMBER + 3;

fn hem_with_status(targets: &[u32]) -> Vec<u8> {
    let hem = Hem {
        version: 7,
        other_type: false,
        unclosed: false,
        position: 3,
        flipped: false,
        form: 1,
        degrees: None,
        gap: Some(2.0),
        length: Some(8.0),
        radius: None,
        setback: None,
    };
    f3d_with_hem_and_records(&synthetic_geometry_smbh(), hem, |records| {
        records.append_unpaired(STATUS_TYPE, STATUS, &status_payload(targets, None));
        let marker = marker_payload("ENTITY_REFERENCE_LOST_USE_CACHE");
        records.append_unpaired(REFERENCE_TYPE, MARKER, &marker);
    })
}

fn charged(bytes: &[u8]) -> usize {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the generated design");
    let code = F3dLossCode::FeatureSelectionReferenceLost.kind();
    let losses = result.report().losses.iter();
    losses.filter(|loss| loss.code == code).count()
}

#[test]
fn a_lost_edge_selection_is_charged_alone_and_in_an_archive() {
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("part.f3d", XREF_ROLE)]);
    for (targets, expected) in [(&[MARKER][..], 1), (&[][..], 0)] {
        let document = hem_with_status(targets);
        assert_eq!(charged(&document), expected);
        let as_root = f3z_archive("root.f3d", &[("root.f3d", &document)]);
        assert_eq!(charged(&as_root), expected);
        let as_member = f3z_archive("root.f3d", &[("root.f3d", &root), ("part.f3d", &document)]);
        assert_eq!(charged(&as_member), expected);
    }
}
