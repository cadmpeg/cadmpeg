// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeDemand, Omitted, Product};
use cadmpeg_core::text::NonBlankString;

use super::{decode_result, decoded, DecodePolicy, DecodeResult, FormatId};
use crate::examples::unit_cube;
use crate::report::Severity;
use crate::CadIr;

fn demand_losses(result: &DecodeResult) -> Vec<&crate::report::loss::LossNote> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == "decode/demand.not-delivered")
        .collect()
}

fn read_back(ir: &CadIr) -> CadIr {
    let text = ir.to_canonical_json().expect("the document writes");
    let (document, _, _) = CadIr::read(
        text.as_bytes(),
        &crate::document::read::ReadOptions::default(),
    )
    .expect("the written document reads")
    .without_sidecar();
    document
}

/// A decode that reads every product lists no omission and writes no
/// `omitted` member (§2.1).
#[test]
fn a_full_decode_writes_no_omitted_member() {
    let result = decode_result(unit_cube().expect("valid unit cube fixture"));
    assert!(result.ir().omitted().is_empty());
    assert!(demand_losses(&result).is_empty());
    let text = result
        .ir()
        .to_canonical_json()
        .expect("the document writes");
    assert!(!text.contains("\"omitted\""), "{text}");
}

/// A product the decoder skipped is listed in the document and charges one
/// Info `decode/demand.not-delivered` that names it (§2.1).
#[test]
fn a_skipped_product_is_listed_and_charged() {
    let mut decoded = decoded(unit_cube().expect("valid unit cube fixture"));
    decoded.body.omit(Product::StoredStates);
    let result = DecodeResult::new(
        decoded,
        FormatId::new("test"),
        DecodeDemand::everything().without(Product::StoredStates),
        &DecodePolicy::default(),
    )
    .unwrap();
    assert!(result.ir().omitted().contains(Product::StoredStates));
    let losses = demand_losses(&result);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(losses[0].severity, Severity::Info);
    assert!(losses[0].message.contains("stored_states"), "{losses:?}");
    let text = result
        .ir()
        .to_canonical_json()
        .expect("the document writes");
    let wire: serde_json::Value = serde_json::from_str(&text).expect("the document is JSON");
    assert_eq!(wire["omitted"], cadmpeg_core::json!(["stored_states"]));
    assert_eq!(read_back(result.ir()).omitted(), result.ir().omitted());
}

#[test]
fn history_and_states_are_reported_only_when_the_decoder_skips_them() {
    let mut decoded = decoded(CadIr::empty());
    decoded.body.omit(Product::ModelingHistory);
    let result = DecodeResult::new(
        decoded,
        FormatId::new("test"),
        DecodeDemand::everything().without(Product::ModelingHistory),
        &DecodePolicy::default(),
    )
    .unwrap();
    let read = read_back(result.ir());
    assert!(read.omitted().contains(Product::ModelingHistory));
    assert!(!read.omitted().contains(Product::StoredStates));
    assert_eq!(demand_losses(&result).len(), 1);
}

/// A reader keeps an omitted name it does not know and writes it back
/// unchanged (§2.1).
#[test]
fn an_unknown_omitted_name_reads_back() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.omitted_mut().insert(Omitted::Unknown(
        NonBlankString::new("display_meshes").expect("a name"),
    ));
    ir.omitted_mut().insert(Product::StoredStates);
    let read = read_back(&ir);
    assert_eq!(read.omitted(), ir.omitted());
    assert_eq!(
        read.omitted().iter().map(Omitted::name).collect::<Vec<_>>(),
        ["display_meshes", "stored_states"]
    );
}
