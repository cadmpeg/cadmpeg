// SPDX-License-Identifier: Apache-2.0

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, Confidence};

use crate::test_support::test_fixtures::{fixture, primary_envelope_fixture_with_broken_metadata};
use crate::InventorCodec;

#[test]
fn detects_only_structurally_corroborated_inventor_cfb() {
    let inventor = fixture(true);
    let unrelated = fixture(false);
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &inventor),
        Confidence::High
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &unrelated),
        Confidence::No
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, b"not a compound file"),
        Confidence::No
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &inventor[..400]),
        Confidence::No
    );
}

#[test]
fn a_compound_file_without_the_rse_storage_has_the_wrong_format() {
    let bytes = cadmpeg_test_support::compound::compound_fixture();
    let refused = InventorCodec.inspect(
        &mut std::io::Cursor::new(bytes),
        &cadmpeg_core::decode::InspectOptions::default(),
    );
    assert!(matches!(
        refused,
        Err(cadmpeg_core::CodecError::WrongFormat(_))
    ));
}

#[test]
fn malformed_metadata_inspection_retains_its_declaration() {
    let mut input = std::io::Cursor::new(primary_envelope_fixture_with_broken_metadata());
    let summary = InventorCodec
        .inspect(&mut input, &cadmpeg_core::decode::InspectOptions::default())
        .expect("malformed metadata remains inspectable");
    let entry = summary
        .entries
        .iter()
        .find(|entry| entry.name.ends_with("/Mseg"))
        .expect("metadata stream entry");
    assert_eq!(entry.attributes["meta_marker"], "RSe Meta Stream Version 8");
    assert_eq!(entry.attributes["meta_stream_version"], "8");
    assert!(entry.attributes.contains_key("framing_error"));
}

#[test]
fn a_noncanonical_stream_chain_loss_names_the_stream() {
    let mut bytes = cadmpeg_test_support::compound::compound_fixture();
    let link = 10 * 512 + 8 * 4;
    bytes[link..link + 4].copy_from_slice(&0xdead_beef_u32.to_le_bytes());
    let arena = DecodeArena::new();
    let (setup, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("build the decode context");
    let snapshot = CompoundSnapshot::new(&setup, root).expect("the snapshot builds");
    let losses = super::deviation_losses(&snapshot, &[]);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert!(loss.message.starts_with("Payload: "), "{}", loss.message);
}
