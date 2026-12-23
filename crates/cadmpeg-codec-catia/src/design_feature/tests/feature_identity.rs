// SPDX-License-Identifier: Apache-2.0
//! feature identity tests.

#![allow(clippy::doc_markdown)]

use cadmpeg_ir::codec::Codec;

use super::{
    catalog_stream, entity_backed_object_graph, object_graph_record,
    standard_catpart_with_design_class, standard_catpart_with_visualization_values_only,
    value_block_stream, CatiaCodec, Cursor, DecodeOptions,
};

#[test]
fn design_field_vocabulary_distinguishes_equal_names_from_distinct_entries() {
    let records = [
        object_graph_record(&[0x12, 0x85, 0x83], &[0xfe]),
        object_graph_record(&[0x12, 0x86, 0x83], &[0xfe]),
    ];
    let mut bytes = entity_backed_object_graph(&records, &[2, 3]);
    bytes.extend(value_block_stream(&[0x81]));
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "Feature",
        "Feature",
    ]));

    let native = crate::native::CatiaNative::decode(&bytes);
    let classes = &native.design_objects[0].field_classes;

    assert_eq!(classes.len(), 2);
    assert_eq!(classes[0].name, classes[1].name);
    assert_ne!(classes[0].entry, classes[1].entry);
}

#[test]
fn visualization_values_do_not_assert_missing_design_intent() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_visualization_values_only()),
            &DecodeOptions::default(),
        )
        .expect("decode visualization-only values");

    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Attribute
            && loss
                .message
                .contains("visualization value block(s) have no reading")
    }));
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.category() != cadmpeg_ir::report::loss::LossCategory::DesignIntent));
}

#[test]
fn decode_does_not_promote_field_class_names_to_features() {
    for class in [
        "Groove",
        "GSMHelix",
        "CircPattern_RadialNumber",
        "GSMPlaneAngle",
        "GSMPlaneOffset",
    ] {
        let decoded = CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart_with_design_class(class)),
                &DecodeOptions::default(),
            )
            .expect("decode field-class vocabulary");

        assert!(decoded.ir().design.features.is_empty());
        let native = crate::native::CatiaNative::load(
            decoded
                .ir()
                .native
                .namespace_any("catia")
                .expect("CATIA native namespace"),
        )
        .expect("load retained field-class vocabulary");
        assert_eq!(
            native.design_objects[0]
                .field_classes
                .iter()
                .map(|class| class.name.as_str())
                .collect::<Vec<_>>(),
            ["CurrentFeature", class]
        );
        assert!(decoded.report().losses.iter().any(|loss| {
            loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
                && loss.message.contains("neutral features")
        }));
    }
}
