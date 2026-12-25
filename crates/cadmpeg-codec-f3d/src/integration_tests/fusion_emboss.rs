// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save that raises a circle by 1 mm on the top face of a box.

use cadmpeg_core::decode::u64_from_index;

use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::f3z_archive;
use crate::test_support::native_fixture::decode_full;
use crate::test_support::zip_fixture::with_member;

const BULK: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";
const META: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/MetaStream.dat";

/// The record index of the Emboss scope, and the starts of its primary and its
/// secondary record in the `BulkStream`.
const SCOPE: u64 = 304;
const PRIMARY: u64 = 38_257;
const SECONDARY: u64 = 38_689;

/// The length of the scope head up to the end of its one control word.
const HEAD: usize = 24;

/// The role byte of the group that holds the embossed face.
const FACE_ROLE: usize = 39_504;

/// The save with the two control words of the fixed operand table. The second
/// word is zero, and the record tables name the moved starts.
fn two_control_words(archive: &[u8]) -> Vec<u8> {
    let archive = with_member(archive, BULK, |bulk| {
        let at = usize::try_from(PRIMARY).unwrap() + HEAD;
        [&bulk[..at], &[0; 4], &bulk[at..]].concat()
    });
    with_member(&archive, META, |meta| {
        let mut moved = meta.to_vec();
        for start in [PRIMARY, SECONDARY] {
            let row = [SCOPE.to_le_bytes(), start.to_le_bytes()].concat();
            let mut rows = meta
                .windows(row.len())
                .enumerate()
                .filter(|(_, bytes)| *bytes == row)
                .map(|(at, _)| at);
            let mut at = rows.next().expect("the row of the scope") + 8;
            assert!(rows.next().is_none());
            let mut last = PRIMARY;
            while let Some(bytes) = meta.get(at..at + 8) {
                let start = u64::from_le_bytes(bytes.try_into().unwrap());
                if start < last || start > u64_from_index(archive.len()) {
                    break;
                }
                if start > PRIMARY {
                    moved[at..at + 8].copy_from_slice(&(start + 4).to_le_bytes());
                }
                last = start;
                at += 16;
            }
        }
        moved
    })
}

/// The number of losses that count uninterpreted scopes.
fn uninterpreted(archive: &[u8]) -> usize {
    let result = decode_full(archive);
    let kind = F3dLossCode::FeatureScopePayloadUninterpreted.kind();
    let losses = &result.report().losses;
    assert!(!losses
        .iter()
        .any(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()));
    losses.iter().filter(|loss| loss.code == kind).count()
}

#[test]
fn an_emboss_is_uninterpreted_only_while_it_leaves_an_operand_unstated() {
    let saved = include_bytes!("../../../../corpus/f3d/emboss_raised.f3d");
    let without_face = with_member(saved, BULK, |bulk| {
        let mut edited = bulk.to_vec();
        assert_eq!(edited[FACE_ROLE], 0x10);
        edited[FACE_ROLE] = 0x11;
        edited
    });
    for (archive, count) in [
        (two_control_words(saved), 0),
        (two_control_words(&without_face), 1),
    ] {
        assert_eq!(uninterpreted(&archive), count);
        let merged = f3z_archive("root.f3d", &[("root.f3d", &archive)]);
        assert_eq!(uninterpreted(&merged), count, "merged archive");
    }
}
