// SPDX-License-Identifier: Apache-2.0
//! The native records that a geometry-depth decode stores.

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::test_bytes::be32;
use crate::test_support::test_container::standard_catpart;
use crate::test_support::test_object_graph::{
    catalog_stream, object_graph_stream, value_block_stream,
};
use crate::CatiaCodec;

/// A standard part whose one value block holds two RGBA display-color
/// packets. No entity record describes their owners, so each binding names the
/// block.
fn colored_part() -> Vec<u8> {
    let mut stream = object_graph_stream();
    stream.extend(value_block_stream(&[
        0x82, 0x38, 0x8e, 0xec, 0x84, 3, 0x14, 0x3d, 0xe0, 0xff, 0x82, 0x38, 0x8e, 0xec, 0x84, 3,
        0xd1, 0x1a, 0x1f, 0xff,
    ]));
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "VPMesh",
    ]));
    let mut file = standard_catpart();
    file.splice(16..16, stream);
    let file_len = u32::try_from(file.len()).expect("bounded CATPart fixture");
    file[8..12].copy_from_slice(&be32(file_len));
    file
}

fn decode(depth: DecodeDepth) -> EditableDecodeResult {
    EditableDecodeResult::from(
        CatiaCodec
            .decode(
                &mut Cursor::new(colored_part()),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .expect("decode the colored part"),
    )
}

fn stored_records(decoded: &EditableDecodeResult) -> BTreeSet<String> {
    decoded
        .ir()
        .native
        .namespace_any("catia")
        .into_iter()
        .flat_map(|namespace| namespace.arenas().iter())
        .filter(|(arena, _)| arena.as_str() != "unknowns")
        .flat_map(|(_, records)| records.iter().map(|record| record.id().to_owned()))
        .collect()
}

/// A geometry-depth decode delivers the neutral model of a design-depth
/// decode and stores only the native records that the model names.
#[test]
fn a_geometry_depth_decode_stores_the_named_native_records() {
    let design = decode(DecodeDepth::Design);
    let geometry = decode(DecodeDepth::Geometry);

    assert_eq!(geometry.ir().geometry, design.ir().geometry);
    assert_eq!(geometry.ir().model, design.ir().model);
    let named = geometry
        .ir()
        .model
        .appearance_bindings
        .iter()
        .filter_map(|binding| binding.native_ref.as_ref())
        .map(|identity| identity.as_str().to_owned())
        .collect::<BTreeSet<_>>();
    assert!(!named.is_empty());
    let held = stored_records(&design);
    assert!(named.is_subset(&held));
    assert!(held.len() > named.len());
    assert_eq!(stored_records(&geometry), named);
    let note = format!(
        "a geometry-depth decode stores {} of the {} `native.catia` records it read: \
         the records that the model names",
        named.len(),
        held.len()
    );
    assert!(
        geometry.report().notes.contains(&note),
        "{:?}",
        geometry.report().notes
    );
    assert!(!design.report().notes.contains(&note));

    let report = cadmpeg_ir::validate::validate_neutral(geometry.ir()).expect("validate");
    assert!(
        report
            .findings
            .iter()
            .all(|finding| finding.severity != cadmpeg_ir::report::Severity::Error),
        "{:#?}",
        report.findings
    );
}
