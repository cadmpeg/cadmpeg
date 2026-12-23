// SPDX-License-Identifier: Apache-2.0
//! A `DerivedContext` record as a timeline item, from its stream bytes to the
//! linked feature.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeDemand, NativeDemand, Product};
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::design::decode::derived_context::CONTEXT_TYPE;
use crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE;
use crate::loss::F3dLossCode;
use crate::records::feature::derived_context::ZERO_GUID;
use crate::test_support::assembly_fixture::f3z_archive;
use crate::test_support::record_archive::RecordArchive;
use crate::test_support::{lp_utf16, push_reference_u64};
use crate::F3dCodec;

const RECORD: u32 = 470;
const GUID: &str = "1111abcd-2222-4333-8444-555555555555";
const NAME: &str = "Source v17";

/// A design whose one timeline item is a derive record without a scope, in
/// the form of version 3 of the base type.
fn design() -> Vec<u8> {
    let mut body = vec![0; 10];
    lp_utf16(&mut body, GUID);
    push_reference_u64(&mut body, 482);
    push_reference_u64(&mut body, 472);
    lp_utf16(&mut body, GUID);
    body.extend_from_slice(&9u64.to_le_bytes());
    lp_utf16(&mut body, GUID);
    body.push(0);
    lp_utf16(&mut body, NAME);
    body.extend_from_slice(&[0, 0, 1, 0, 0, 0, 0]);
    body.extend_from_slice(&[0; 4]);
    push_reference_u64(&mut body, 479);
    body.extend_from_slice(&[0; 8 + 4 + 20]);
    body.extend_from_slice(&3u32.to_le_bytes());
    lp_utf16(&mut body, ZERO_GUID);
    body.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    lp_utf16(&mut body, "DerivedContext");
    body.extend_from_slice(&1u32.to_le_bytes());
    body.extend_from_slice(&[0; 8 + 4 + 3]);
    push_reference_u64(&mut body, 478);
    body.extend_from_slice(&[0, 0xFF, 0xFF, 0xFF, 0xFF]);
    body.extend_from_slice(&177u32.to_le_bytes());
    body.extend_from_slice(&0.5f64.to_le_bytes());
    body.extend_from_slice(&177u32.to_le_bytes());
    push_reference_u64(&mut body, 477);
    body.extend_from_slice(&[0; 2]);
    push_reference_u64(&mut body, 476);
    body.extend_from_slice(&[0; 2]);

    let mut records = RecordArchive::new();
    records.derive(CONTEXT_TYPE, EXTERNAL_DERIVE_TYPE);
    records.class(EXTERNAL_DERIVE_TYPE, 3, &[]);
    records.append_unpaired((CONTEXT_TYPE, 2), RECORD, &body);
    records.finish(&super::synthetic_geometry_smbh(), RECORD)
}

fn decode(bytes: &[u8], demand: DecodeDemand) -> DecodeResult {
    let options = DecodeOptions {
        demand,
        ..DecodeOptions::default()
    };
    let result = F3dCodec.decode(&mut Cursor::new(bytes), &options).unwrap();
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    result
}

/// The names of the external documents that the features of `result` link.
fn linked(result: &DecodeResult) -> Vec<&str> {
    let ir = result.ir();
    ir.design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Stored {
                origin: StoredOrigin::Linked(link),
                ..
            } => Some(&link.document.as_ref()?.definition),
            _ => None,
        })
        .map(|id| {
            let definitions = &ir.model.product_definitions;
            let definition = definitions.iter().find(|row| row.id == *id).unwrap();
            assert!(matches!(definition.storage, Storage::External(_)));
            definition.source_name.as_deref().unwrap()
        })
        .collect()
}

fn assumes_a_source(result: &DecodeResult) -> bool {
    let code = F3dLossCode::FeatureDerivedSourceAssumed.kind();
    result.report().losses.iter().any(|loss| loss.code == code)
}

#[test]
fn a_derive_record_in_the_timeline_links_its_document_alone_and_in_an_archive() {
    let design = design();
    let archive = f3z_archive("root.f3d", &[("root.f3d", &design)]);
    let everything = DecodeDemand::everything();
    for bytes in [&design, &archive] {
        for demand in [everything, everything.with_native(NativeDemand::None)] {
            let result = decode(bytes, demand);
            assert_eq!(linked(&result), [NAME]);
            assert!(assumes_a_source(&result));
        }
    }
}

#[test]
fn a_decode_without_the_modeling_history_reports_no_derive_source() {
    let design = design();
    let archive = f3z_archive("root.f3d", &[("root.f3d", &design)]);
    let slice = DecodeDemand::everything().without(Product::ModelingHistory);
    for bytes in [&design, &archive] {
        for demand in [slice, slice.with_native(NativeDemand::None)] {
            let result = decode(bytes, demand);
            assert!(linked(&result).is_empty());
            assert!(!assumes_a_source(&result));
            let definitions = &result.ir().model.product_definitions;
            assert!(definitions
                .iter()
                .all(|row| !matches!(row.storage, Storage::External(_))));
        }
    }
}
