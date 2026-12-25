// SPDX-License-Identifier: Apache-2.0
//! The losses of the archive entry of a T-spline cage.

use std::io::{Cursor, Write};

use crate::loss::F3dLossCode;

const ENTRY: &str = "FusionAssetName[Active]/TSplines.BlobParts/TSpline.cage.tsm";

/// The cages and the losses of an archive whose one cage entry holds the quad
/// cage with the records `extra` and the grip weight `weight` at its first
/// vertex.
fn decode(extra: &str, weight: &str) -> (usize, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let source = format!(
        "#TS0200\n{}{extra}0g 0 0 0 {weight}\n0g 1 0 0 1\n0g 1 1 0 1\n0g 0 1 0 1\n",
        super::QUAD_TOPOLOGY
    );
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut archive, stored);
    archive.start_file(ENTRY, stored).unwrap();
    archive.write_all(source.as_bytes()).unwrap();
    let archive = archive.finish().unwrap().into_inner();
    let mut given_up = Vec::new();
    let (cages, losses) = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::design::test_support::with_test_decode_context(|ctx| {
            super::super::decode(ctx, scan, &mut given_up)
        })
    })
    .unwrap();
    assert!(given_up.is_empty());
    (cages.len(), losses)
}

#[test]
fn a_cage_of_read_records_charges_no_loss() {
    assert_eq!(decode("", "1"), (1, Vec::new()));
}

#[test]
fn a_record_of_an_unread_kind_is_named_with_its_entry_and_keeps_the_cage() {
    let (cages, losses) = decode("vendor-extension 1 2 3\n", "1");
    assert_eq!(cages, 1);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, F3dLossCode::TsplineRecordUntyped.kind());
    assert!(loss.message.contains(ENTRY), "{}", loss.message);
    assert!(
        loss.message.contains("vendor-extension=1"),
        "{}",
        loss.message
    );
}

#[test]
fn a_rational_grip_weight_is_named_with_its_entry_and_keeps_the_cage() {
    let (cages, losses) = decode("", "0.5");
    assert_eq!(cages, 1);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::TsplineVertexWeightUntransferred.kind()
    );
    assert!(loss.message.contains(ENTRY), "{}", loss.message);
    assert!(
        loss.message.contains("1 control vertex(es)"),
        "{}",
        loss.message
    );
}
