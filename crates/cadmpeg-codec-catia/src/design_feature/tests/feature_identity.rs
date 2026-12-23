// SPDX-License-Identifier: Apache-2.0
//! feature identity tests.

#![allow(clippy::doc_markdown)]

use cadmpeg_ir::codec::Codec;

use super::{
    catalog_stream, entity_backed_object_graph, object_graph_from_records, object_graph_record,
    standard_catpart_with_design_class, standard_catpart_with_visualization_values_only,
    transfer_design_features, value_block_stream, CatiaCodec, Cursor, DecodeOptions,
    SeparatorField,
};

/// A plane field of entity 2 whose class is catalog entry 4 and whose declared
/// name is catalog entry `name`.
fn principal_plane_field(name: u32) -> SeparatorField {
    SeparatorField::new(0x14, 0xa4, 2, 4, None).named(name)
}

#[test]
fn exact_owner_class_selects_the_sketch_over_a_plane_candidate() {
    let plane = SeparatorField::new(0x14, 0xa4, 4, 4, None)
        .named(6)
        .with_payload(&[0xfe]);
    let sketch = SeparatorField::new(0x04, 0xa5, 5, 5, None).with_payload(&[0xfe]);
    let records = [plane.clone(), plane, sketch];
    let mut bytes = entity_backed_object_graph(&records, &[2, 3, 4]);
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "GSMPlane",
        "PRTSketch",
        "xy-plane",
    ]));
    let native = crate::native::CatiaNative::decode(&bytes);

    let candidate = native
        .design_objects
        .iter()
        .find(|object| object.owner_entity_id == 4)
        .expect("synthetic dual-candidate object");
    assert_eq!(candidate.field_classes[0].name, "GSMPlane");
    assert_eq!(
        native.object_graphs[0].records[0].declared_name.as_deref(),
        Some("xy-plane")
    );
    assert_eq!(candidate.owner_entity_id, 4);
    assert_eq!(
        candidate
            .owner_class
            .as_ref()
            .map(|class| class.name.as_str()),
        Some("PRTSketch")
    );
    assert_eq!(
        candidate.owner_design_object,
        Some(native.design_objects[1].id.clone())
    );
    let transfer = crate::test_support::with_service_context(|ctx| {
        crate::design_feature::transfer_design_features(
            ctx,
            &native,
            &crate::decode::ModelingGraphScope::Unscoped,
        )
    })
    .unwrap();

    assert_eq!(transfer.operations.len(), 1);
    assert!(matches!(
        transfer.operations[0].operation,
        crate::operation::Operation::Sketch(_)
    ));
    assert_eq!(transfer.operations[0].native_ref, candidate.id);
    assert_eq!(transfer.sketches().count(), 1);
    assert_eq!(transfer.consumed_records().count(), 1);
    assert!(transfer.principal_plane_records.is_empty());
}

#[test]
fn complete_standalone_principal_plane_declarations_transfer_one_history_node() {
    use crate::operation::{Operation, PrincipalPlane};

    for (name, plane) in [
        ("xy-plane", PrincipalPlane::Xy),
        ("yz-plane", PrincipalPlane::Yz),
        ("zx-plane", PrincipalPlane::Zx),
    ] {
        let declaration = principal_plane_field(5).with_payload(&[0xfe]);
        let records = [declaration.clone(), declaration];
        let mut bytes = entity_backed_object_graph(&records, &[2, 3]);
        bytes.extend(catalog_stream(&[
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            "GSMPlane",
            name,
        ]));
        let native = crate::native::CatiaNative::decode(&bytes);

        let transfer = crate::test_support::with_service_context(|ctx| {
            crate::design_feature::transfer_design_features(
                ctx,
                &native,
                &crate::decode::ModelingGraphScope::Unscoped,
            )
        })
        .unwrap();

        assert!(transfer.sketches().next().is_none());
        assert_eq!(transfer.operations.len(), 1);
        assert_eq!(
            transfer.operations[0].operation,
            Operation::Origin { plane }
        );
        assert_eq!(
            transfer.operations[0].ordinal,
            native.design_objects[0].first_field_byte_offset
        );
        assert_eq!(
            transfer.principal_plane_records,
            native.design_objects[0].fields.iter().cloned().collect()
        );
        let excluded = crate::test_support::with_service_context(|ctx| {
            crate::design_feature::transfer_design_features(
                ctx,
                &native,
                &crate::decode::ModelingGraphScope::Unresolved,
            )
        })
        .unwrap();
        assert!(excluded.operations.is_empty());
        assert!(excluded.consumed_records().next().is_none());
    }
}

#[test]
fn principal_plane_history_identity_admission_precedes_transfer() {
    let declaration = principal_plane_field(5).with_payload(&[0xfe]);
    let records = [declaration.clone(), declaration];
    let mut bytes = entity_backed_object_graph(&records, &[2, 3]);
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "GSMPlane",
        "xy-plane",
    ]));
    for id in ["catia:graph:object#owner:child", "short"] {
        let mut native = crate::native::CatiaNative::decode(&bytes);
        let old_id = std::mem::replace(&mut native.design_objects[0].id, id.to_owned());
        for record in native
            .object_graphs
            .iter_mut()
            .flat_map(|graph| &mut graph.records)
        {
            if record.design_object.as_deref() == Some(old_id.as_str()) {
                record.design_object = Some(id.to_owned());
            }
        }
        let result = crate::test_support::with_service_context(|ctx| {
            transfer_design_features(ctx, &native, &crate::decode::ModelingGraphScope::Unscoped)
        });
        if id == "short" {
            assert!(matches!(
                result,
                Err(cadmpeg_core::CodecError::Malformed(_))
            ));
        } else {
            let transfer = result.unwrap();
            assert_eq!(transfer.operations.len(), 1);
            assert_eq!(
                transfer.operations[0].id.as_str(),
                "catia:graph:feature#owner:child"
            );
            assert_eq!(transfer.principal_plane_records.len(), 2);
        }
    }
}

#[test]
fn mixed_or_payload_bearing_principal_plane_fields_do_not_transfer() {
    for (records, catalog) in [
        (
            vec![
                principal_plane_field(5).with_payload(&[0xfe]),
                principal_plane_field(6).with_payload(&[0xfe]),
            ],
            vec![
                "CATCatalogManager",
                "catalogManager",
                "catalogLinks",
                "",
                "GSMPlane",
                "xy-plane",
                "yz-plane",
            ],
        ),
        (
            vec![
                principal_plane_field(5).with_payload(&[0xfe]),
                principal_plane_field(5).with_payload(&[0x80, 0xfe]),
            ],
            vec![
                "CATCatalogManager",
                "catalogManager",
                "catalogLinks",
                "",
                "GSMPlane",
                "xy-plane",
            ],
        ),
    ] {
        let mut bytes = entity_backed_object_graph(&records, &[2, 3]);
        bytes.extend(catalog_stream(&catalog));
        let native = crate::native::CatiaNative::decode(&bytes);

        let transfer = crate::test_support::with_service_context(|ctx| {
            crate::design_feature::transfer_design_features(
                ctx,
                &native,
                &crate::decode::ModelingGraphScope::Unscoped,
            )
        })
        .unwrap();

        assert!(transfer.operations.is_empty());
        assert!(transfer.principal_plane_records.is_empty());
    }
}

#[test]
fn design_field_vocabulary_distinguishes_equal_names_from_distinct_entries() {
    let mut bytes = object_graph_from_records(&[
        object_graph_record(&[0x12, 0x82, 0x84], &[0xfe]),
        object_graph_record(&[0x12, 0x82, 0x85], &[0xfe]),
    ]);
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
            && loss.message.contains("schema-selected presentation value")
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
