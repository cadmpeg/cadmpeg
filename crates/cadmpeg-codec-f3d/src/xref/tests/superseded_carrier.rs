// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

use crate::test_support::legacy_attributed_external_placement;
use crate::test_support::native_fixture::f3d_native;
use crate::F3dCodec;

use super::document_with_placement;

/// A Component Insert construction that supersedes a legacy external carrier
/// lends the carrier its transform; one for another carrier does not, and the
/// carrier's own transform no longer matches once it is superseded.
#[test]
fn a_superseded_legacy_external_carrier_holds_the_construction_transform() {
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let frame = legacy_attributed_external_placement(role, true, None);
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(document_with_placement(role, frame)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let native = f3d_native(decoded.ir());
    let reference = &native.xref_references[0];
    assert_eq!(
        reference
            .placement_source
            .as_ref()
            .unwrap()
            .carrier_record_index,
        10
    );
    let insert = [
        [1.0, 0.0, 0.0, 5.0],
        [0.0, 1.0, 0.0, 6.0],
        [0.0, 0.0, 1.0, 7.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut superseded = reference.clone();
    superseded.transform =
        Some(crate::records::xref::XrefPlacementTransform::try_from(insert).unwrap());
    assert!(super::super::placement_source_matches(reference).unwrap());
    assert!(!super::super::placement_source_matches(&superseded).unwrap());
    assert!(super::super::placement_source_matches_with(&superseded, &[(10, insert)]).unwrap());
    assert!(!super::super::placement_source_matches_with(&superseded, &[(11, insert)]).unwrap());
    assert!(!super::super::placement_source_matches_with(reference, &[(10, insert)]).unwrap());
}
