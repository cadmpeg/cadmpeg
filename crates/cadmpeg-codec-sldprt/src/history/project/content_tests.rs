// SPDX-License-Identifier: Apache-2.0
//! Ordered source content in native history records.

use crate::records::FeatureContent;
use crate::test_support::container::{make_block, outer_header, scan};

#[test]
fn native_history_keeps_repeated_text() {
    let mut source = outer_header();
    source.extend(make_block(
        0x43,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Item">source text<!---->source text</Feature></Keywords>"#,
    ));
    let scan = scan(&source);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &source,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let histories = crate::history::histories(
        &ctx,
        &scan,
        &mut cadmpeg_ir::annotations::Annotations::default(),
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(
        histories[0].features[0].content,
        vec![
            FeatureContent::Text("source text".into()),
            FeatureContent::Text("source text".into()),
        ]
    );
}
