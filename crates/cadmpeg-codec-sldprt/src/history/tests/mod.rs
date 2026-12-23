// SPDX-License-Identifier: Apache-2.0
//! Feature-history reference, projection, and write-prepare tests.

use crate::records::Feature;
use crate::records::FeatureSource;
use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::bare_feature;
use crate::test_support::history::bare_lane;
use crate::test_support::history::with_history;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn history_from_nameless_block_keeps_annotation_owner() {
    let payload = br#"<Keywords Name="Part"><Configuration Name="Default"/><Feature id="1" Name="Boss"/></Keywords>"#;
    let (histories, annotations, _) = parsed_histories("", payload);

    assert_eq!(histories.len(), 1);
    assert!(!histories[0].features.is_empty());
    assert!(annotations
        .provenance
        .values()
        .any(|provenance| provenance.stream() == "block@8"));
}

/// The histories, annotations and losses that a decode reads from a part
/// whose one block is the member `name` holding `payload`.
pub(in crate::history) fn parsed_histories(
    name: &str,
    payload: &[u8],
) -> (
    Vec<crate::records::FeatureHistory>,
    cadmpeg_ir::annotations::Annotations,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let mut source = outer_header();
    source.extend(make_block(0x43, name, payload));
    let scan = crate::test_support::container::scan(&source);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &source,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    let mut losses = Vec::new();
    let histories =
        super::histories(&ctx, &scan, &mut annotations, &mut losses, &mut Vec::new()).unwrap();
    (histories, annotations, losses)
}

/// A part with a triangle body and the keyword history `keywords`.
fn keyword_part(keywords: &[u8]) -> Vec<u8> {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", keywords));
    source
}

/// [`keyword_part`] with a lane that declares `classes`.
fn classed_part(keywords: &[u8], classes: &[(&str, &str, u32)]) -> Vec<u8> {
    with_history(sldprt_with_body(&triangle_body()), keywords, classes)
}

fn decode_source(source: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap()
}

pub(in crate::history) fn feature(id: &str, source_id: Option<&str>, ordinal: u32) -> Feature {
    Feature {
        source_id: source_id
            .map(|source_id| FeatureSource::try_from(source_id).expect("test feature source id")),
        ordinal,
        kind: "Custom".into(),
        ..bare_feature(id)
    }
}

pub(in crate::history) fn feature_input_lane(
    id: &str,
    configuration: Option<&str>,
) -> crate::records::FeatureInputLane {
    crate::records::FeatureInputLane {
        configuration: configuration.map(str::to_string),
        ..bare_lane(id)
    }
}

mod configuration_identity;
mod diagnostics;
mod equations;
mod extrusion_profile;
mod feature_operations;
mod keywords_text;
mod metadata;
mod sketch_bind;
mod sketch_relations;
mod tree_binding;
