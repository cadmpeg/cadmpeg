// SPDX-License-Identifier: Apache-2.0

use crate::test_support::decode_prt;
use crate::test_support::nx_arena;
use crate::test_support::test_om::global_variable_expressions;
use crate::test_support::test_om::offset_only_indexed_om_section;
use crate::test_support::test_om::offset_only_indexed_om_section_with_control;
use crate::test_support::test_om::offset_only_indexed_om_section_with_index_values;
use crate::test_support::test_om::size_framed_om_section;
use crate::test_support::test_prt::prt_with_arrangement_attribute;
use crate::test_support::test_wire::assert_canonical_wire;
use crate::test_support::test_wire::assert_rejects_edit;
use cadmpeg_core::bytes::find;
use cadmpeg_core::serde_erase::json;

fn parameter_formula(
    id: &str,
    table: &str,
    name: &str,
    unit: super::ExpressionUnit,
    formula: &str,
    value: Option<f64>,
) -> super::ParameterFormula {
    super::ParameterFormula {
        id: id.into(),
        owner: None,
        declaration: None,
        name: crate::om::parameter_name::ParameterName::new(name.to_string()),
        unit,
        expression: formula.into(),
        value: value.map(|value| cadmpeg_ir::scalar::FiniteReal::try_from(value).unwrap()),
        cached_value: None,
        source_entry: "part".into(),
        source_table: cadmpeg_core::text::NonBlankString::new(table).unwrap(),
        source_offset: 0,
    }
}

#[track_caller]
fn assert_evaluated(
    mut expressions: Vec<super::ParameterFormula>,
    expected: &[(usize, Option<f64>)],
) {
    super::evaluate_expression_graphs(&mut expressions);
    for &(index, value) in expected {
        assert_eq!(
            expressions[index]
                .value
                .map(cadmpeg_ir::scalar::FiniteReal::get),
            value,
            "expression {index}"
        );
    }
}

#[test]
fn data_block_reference_wire_preserves_feature_token_and_rejects_mismatch() {
    for (value, raw) in [
        (0, vec![0]),
        (0, vec![0x80, 0]),
        (0, vec![0x90, 0, 0]),
        (6466, vec![0x90, 0x19, 0x42]),
    ] {
        let wire = cadmpeg_core::json!({"id":"reference", "data_block":"block", "ordinal":0,
            "object_id":value, "raw_object_id":cadmpeg_ir::native::bytes::NativeBytes::from(raw), "source_offset":12});
        let record: super::DataBlockReference = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(record).unwrap(), wire);
    }
    for (value, raw) in [
        (1, vec![0]),
        (0, vec![0xff]),
        (0, vec![0xf0, 0]),
        (0, vec![0x90, 0]),
        (0, vec![0, 0]),
    ] {
        let wire = cadmpeg_core::json!({"id":"reference", "data_block":"block", "ordinal":0,
            "object_id":value, "raw_object_id":cadmpeg_ir::native::bytes::NativeBytes::from(raw), "source_offset":12});
        assert!(json::from_value::<super::DataBlockReference>(wire)
            .unwrap_err()
            .to_string()
            .contains("object_id/raw_object_id"));
    }
}

mod expression_wire;
mod native_units;
mod state_counters;

#[test]
fn om_offset_store_values_precede_unique_product_anchor() {
    let mut bytes = vec![0, 0];
    bytes.extend_from_slice(&7u32.to_le_bytes());
    bytes.extend_from_slice(&0x1020u32.to_le_bytes());
    bytes.extend_from_slice(b"\x04\x01\x0eNX 2027.3102\0tail");
    assert_eq!(
        crate::om::offset_store_control_form(&bytes, None),
        Some(crate::om::OffsetStoreControlForm::ProductAnchored {
            leading_value: Some(
                crate::om::control_leading_value::ControlLeadingValue::from_wire(2, 0).unwrap()
            ),
            values: cadmpeg_core::nonempty::NonEmpty::new([7, 0x1020]).unwrap(),
        })
    );

    let mut nonzero_leading = vec![0x34, 0x12, 0x00];
    nonzero_leading.extend_from_slice(&7u32.to_le_bytes());
    nonzero_leading.extend_from_slice(b"\x04\x01\x0eNX 2027.3102\0tail");
    assert_eq!(
        crate::om::offset_store_control_form(&nonzero_leading, None),
        Some(crate::om::OffsetStoreControlForm::ProductAnchored {
            leading_value: Some(
                crate::om::control_leading_value::ControlLeadingValue::from_wire(3, 0x1234)
                    .unwrap()
            ),
            values: cadmpeg_core::nonempty::NonEmpty::new([7]).unwrap(),
        })
    );

    let mut duplicate = bytes;
    duplicate.extend_from_slice(b"\x04\x01\x0eNX 2027.3102\0");
    assert!(crate::om::offset_store_control_form(&duplicate, None).is_none());
    assert_eq!(
        super::control_index_data_block(2, 700, 496).as_deref(),
        Some("nx:om-data-blocks-2:block#496")
    );
    assert!(super::control_index_data_block(2, 700, 700).is_none());
}

#[test]
fn data_block_reference_route_resolves_unique_target() {
    let container =
        crate::test_support::test_prt::ug_part_container(offset_only_indexed_om_section());
    let record = super::ObjectRecord {
        id: "test-record".to_owned(),
        object_id: (42, 0),
        section_ordinal: 0,
        record_ordinal: 0,
        section_offset: 0,
        byte_len: 0,
        sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
        stable_identity: None,
        dependencies: Vec::new(),
        dependents: Vec::new(),
        source_entry: "/Root/UG_PART/UG_PART".to_owned(),
        source_offset: 0,
    };
    let records = [record];
    let references = super::data_block_references(&container, &records, &[])
        .expect("data block reference projection");
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].target_record.as_deref(), Some("test-record"));
}

fn part_color_container_with_names(
    names: crate::test_support::test_om::ColorNames,
) -> crate::container::Container<'static> {
    let table = crate::test_support::test_om::color_table(&[0x80, 0xc8], names);
    let mut section = offset_only_indexed_om_section();
    let class = b"UGS::COLOR_table";
    assert_eq!(class.len(), b"UGS::ModlFeature".len());
    section[9..9 + class.len()].copy_from_slice(class);
    section.extend_from_slice(&table);
    let index_start = 8 + 1 + class.len() + 1;
    let end_at = index_start + 3 * 4;
    let end = u32::try_from(section.len()).expect("test color section length");
    section[end_at..end_at + 4].copy_from_slice(&end.to_le_bytes());
    crate::test_support::test_prt::ug_part_container(section)
}

#[test]
fn part_color_route_projects_complete_palette() {
    for names in [
        crate::test_support::test_om::ColorNames::Roster,
        crate::test_support::test_om::ColorNames::ReversedRoster,
    ] {
        let container = part_color_container_with_names(names);
        let (tables, definitions) =
            super::part_color_tables(&container).expect("part color projection");
        assert_eq!(tables.len(), 1);
        assert_eq!(definitions.len(), 216);
        assert_eq!(definitions[0].name, "Color 1");
        assert_eq!(definitions[215].name, "Color 216");
    }
}

#[test]
fn part_color_route_reads_palette_from_model_section() {
    let mut section = size_framed_om_section();
    let class_at = find(&section, b"UGS::FEATURE_RECORD").expect("class name");
    section.splice(
        class_at - 1..class_at + b"UGS::FEATURE_RECORD".len(),
        std::iter::once(u8::try_from(b"UGS::COLOR_table".len() + 1).expect("class length"))
            .chain(*b"UGS::COLOR_table"),
    );
    let table = crate::test_support::test_om::color_table(
        &[0x80, 0xc8],
        crate::test_support::test_om::ColorNames::ReversedRoster,
    );
    section.extend_from_slice(&table);
    let new_payload_len = u32::try_from(section.len() - 16).expect("payload length");
    section[8..12].copy_from_slice(&new_payload_len.to_be_bytes());
    let model_offset = 12_usize + 20 + 4;
    let mut payload = [2_u32, 1, 99]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.extend_from_slice(&u64::try_from(model_offset).expect("offset").to_le_bytes());
    payload.extend_from_slice(&[0; 4]);
    payload.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    payload.extend_from_slice(&section);
    let container = crate::test_support::test_prt::ug_part_container(payload);
    let (tables, definitions) =
        super::part_color_tables(&container).expect("model-section color projection");
    assert_eq!(tables.len(), 1);
    assert_eq!(definitions.len(), 216);
    assert_eq!(definitions[0].name, "Color 1");
    assert_eq!(definitions[1].name, "Color 2");
    assert_eq!(definitions[215].name, "Color 216");
}

#[test]
fn control_form_wire_checks_nonempty_counts_and_derived_length() {
    let json = r#"{"id":"c","data_block":"b","kind":"zero_prefixed","value_count":2,"byte_len":8,"source_offset":0}"#;
    assert_canonical_wire::<super::DataBlockControlForm>(json);
    for (field, invalid) in [("value_count", 0), ("byte_len", 0), ("byte_len", 7)] {
        assert_rejects_edit::<super::DataBlockControlForm>(
            json,
            &format!("/{field}"),
            invalid,
            field,
        );
    }
    let json = r#"{"id":"c","data_block":"b","kind":"product_anchored","value_count":2,"byte_len":1,"source_offset":0}"#;
    assert_canonical_wire::<super::DataBlockControlForm>(json);
    for field in ["value_count", "byte_len"] {
        assert_rejects_edit::<super::DataBlockControlForm>(json, &format!("/{field}"), 0, field);
    }
}

#[test]
fn control_leading_value_preserves_wire_and_rejects_width_mismatch() {
    let json = r#"{"id":"c","data_block":"b","kind":"product_anchored","value_count":2,"leading_value_width":2,"leading_value":0,"byte_len":26,"source_offset":0}"#;
    assert_canonical_wire::<super::DataBlockControlForm>(json);
    let mut wire: serde_json::Value = serde_json::from_str(json).unwrap();
    wire["leading_value_width"] = 4.into();
    assert!(
        json::from_value::<super::DataBlockControlForm>(wire.clone())
            .unwrap_err()
            .to_string()
            .contains("leading_value_width")
    );
    wire["leading_value_width"] = 2.into();
    wire["leading_value"] = 65536.into();
    assert!(json::from_value::<super::DataBlockControlForm>(wire)
        .unwrap_err()
        .to_string()
        .contains("leading_value"));
}

#[test]
fn data_block_control_index_value_resolves_in_range_target() {
    let mut section = offset_only_indexed_om_section_with_index_values();
    let control = [0, 0, 7, 0, 0, 0, 0x20, 0x10, 0, 0];
    let at = find(&section, &control).expect("control prefix in synthetic section");
    section[at + 2..at + 6].copy_from_slice(&1u32.to_le_bytes());
    let file = crate::test_support::test_prt::ug_part_prt(section);
    let container =
        crate::container::scan_bytes(file.as_slice()).expect("in-range control target fixture");
    container.indexed_om_sections();
    let values =
        crate::test_support::with_decode_context(|ctx| super::data_block_controls(ctx, &container))
            .expect("in-range control projection")
            .index_values;
    assert_eq!(
        values[0].target_data_block.as_deref(),
        Some("nx:om-data-blocks-0:block#1")
    );
}

#[test]
fn offset_store_class_identities_span_ordered_registries() {
    let mut store =
        offset_only_indexed_om_section_with_control(&[0, 1, 0, 0, 0, 10, 0, 0, 0, 5, 0, 0]);
    store.extend_from_slice(&size_framed_om_section());
    let container = crate::test_support::test_prt::ug_part_container(store);

    let classes = cadmpeg_core::decode::test_support::with_decode_context_over(
        &[0],
        |_| {},
        |ctx| super::data_block_controls(ctx, &container),
    )
    .expect("test OM class ordinals")
    .class_references;
    assert_eq!(classes.len(), 1);
    assert_eq!(classes[0].class_ordinal, 1);
    assert_eq!(
        classes[0].class.as_ref().map(|class| class.name.as_str()),
        Some("UGS::FEATURE_RECORD")
    );
    assert!(classes[0].class.is_some());
}

#[test]
fn offset_store_class_identities_on_legacy_registry_report_loss() {
    let mut store =
        offset_only_indexed_om_section_with_control(&[0, 1, 0, 0, 0, 10, 0, 0, 0, 5, 0, 0]);
    store.extend_from_slice(&size_framed_om_section());
    let result = decode_prt(crate::test_support::test_prt::ug_part_prt(store));
    let classes = crate::test_support::nx_arena::<super::DataBlockControlClassReference>(
        result.ir(),
        "data_block_control_class_references",
    );
    assert_eq!(classes.len(), 1);
    assert_eq!(classes[0].class_ordinal, 1);
    assert_eq!(
        classes[0].class.as_ref().map(|class| class.name.as_str()),
        Some("UGS::FEATURE_RECORD")
    );
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::NxLossCode::OffsetStoreControlUntyped.kind())
        .collect::<Vec<_>>();
    assert_eq!(
        losses.len(),
        1,
        "legacy class list must charge one OffsetStoreControlUntyped loss: {losses:?}"
    );
    assert!(
        losses[0].message.starts_with("1 "),
        "loss must state count: {}",
        losses[0].message
    );
}

#[test]
fn offset_store_class_identities_bounded_entry_keeps_prefix_and_spares_same_name_sibling() {
    let mut store =
        offset_only_indexed_om_section_with_control(&[0, 1, 0, 0, 0, 10, 0, 0, 0, 5, 0, 0]);
    store.extend_from_slice(&size_framed_om_section());
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", store.clone()),
        ("/Root/UG_PART/UG_PART", store),
    ]);
    let bounded = crate::container::scan_bytes(file.as_slice()).expect("bounded om container");
    let mut sections = Vec::new();
    let mut control_forms = Vec::new();
    for (entry_index, entry) in bounded.entries.iter().enumerate() {
        let Some((_, payload)) = entry.payload_in(file.as_slice()) else {
            continue;
        };
        let budget =
            cadmpeg_core::decode::WorkBudget::new(crate::om::MAX_INDEXED_SECTION_REGISTRY_WORK);
        for section in crate::om::indexed_sections(payload, &budget) {
            let form = section.as_offset_only().and_then(|(control, _, records)| {
                crate::om::offset_store_control_form(
                    control.bytes,
                    records.first().map(|record| record.bytes),
                )
            });
            sections.push((entry_index, section));
            control_forms.push(form);
        }
    }
    assert_eq!(sections.len(), 2);
    let first_entry_index = sections[0].0;
    let second_entry_index = sections[1].0;
    assert_ne!(first_entry_index, second_entry_index);
    assert_eq!(
        bounded.entries[first_entry_index].name,
        bounded.entries[second_entry_index].name
    );
    bounded
        .indexed_section_layouts
        .set(crate::container::IndexedSectionCache::Borrowed {
            sections,
            blocks: std::collections::BTreeMap::new(),
            control_forms,
            bounded_entries: vec![first_entry_index],
        })
        .expect("cache is empty");
    let controls =
        crate::test_support::with_decode_context(|ctx| super::data_block_controls(ctx, &bounded))
            .expect("data block controls");
    assert_eq!(controls.class_references.len(), 2);
    for reference in &controls.class_references {
        assert_eq!(
            reference.class.as_ref().map(|class| class.name.as_str()),
            Some("UGS::FEATURE_RECORD")
        );
    }
    assert_eq!(
        controls.bounded_class_references, 1,
        "only the bounded entry index ({first_entry_index}) should be counted, not its same-name sibling ({second_entry_index})"
    );
}

#[test]
fn om_numeric_expression_retains_formula_without_literal_value() {
    let text = b"(Number [mm]) p9: p2 * 2 + p7_radius; ";
    let bytes = global_variable_expressions(&[text]);

    let expressions = crate::om::numeric_expressions(&bytes);
    assert_eq!(expressions.len(), 1);
    assert_eq!(expressions[0].name.as_str(), "p9");
    assert_eq!(expressions[0].expression, "p2 * 2 + p7_radius");
    assert_eq!(expressions[0].constant_value(), None);
}

#[test]
fn nx_part_attributes_require_typed_atomic_xml() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<UgAttributes version="4" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Attribute owner="part" pdmBased="false" title="legacy" utf8title="Material"
    value="legacy-value" utf8value="Steel" version="3" xsi:type="StringAttributeType"/>
</UgAttributes>"#;
    let attributes = crate::test_support::with_decode_context(|ctx| {
        super::parse_part_attributes(ctx, xml, 7, "/Root/part/attrs", 100)
    })
    .expect("typed part attributes stay within session limits")
    .expect("typed attributes");
    assert_eq!(attributes.len(), 1);
    assert_eq!(attributes[0].id, "nx:part-attributes-7:attribute#0");
    assert_eq!(attributes[0].title, "Material");
    assert_eq!(attributes[0].value, "Steel");
    assert_eq!(attributes[0].value_type, "StringAttributeType");
    assert_eq!(attributes[0].pdm_based, Some(false));
    assert!(attributes[0].source_offset > 100);

    let mut terminated = xml.to_vec();
    terminated.push(0);
    assert_eq!(
        crate::test_support::with_decode_context(|ctx| {
            super::parse_part_attributes(ctx, &terminated, 7, "/Root/part/attrs", 100)
        })
        .expect("terminated part attributes stay within session limits")
        .expect("terminated typed attributes"),
        attributes
    );
    terminated.push(0);
    assert!(crate::test_support::with_decode_context(|ctx| {
        super::parse_part_attributes(ctx, &terminated, 7, "/Root/part/attrs", 100)
    })
    .expect("malformed part attributes stay within session limits")
    .is_none());

    let malformed = find(xml, b"pdmBased=\"false\"")
        .map(|at| {
            let mut malformed = xml.to_vec();
            malformed[at + b"pdmBased=\"".len()..at + b"pdmBased=\"false".len()]
                .copy_from_slice(b"maybe");
            malformed
        })
        .expect("required invariant");
    assert!(crate::test_support::with_decode_context(|ctx| {
        super::parse_part_attributes(ctx, &malformed, 7, "/Root/part/attrs", 100)
    })
    .expect("invalid part attributes stay within session limits")
    .is_none());
}

#[test]
fn class_registry_metadata_requires_a_complete_tail() {
    let legacy_definition = crate::om::TypeDefinition {
        offset: 0,
        name: "UGS::FEATURE_RECORD",
        registry_tail: &[
            0xa0, 0x81, 0x21, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x06,
        ],
    };

    let legacy = super::ClassDefinitionWire::from(super::ClassDefinition {
        definition: super::RegistryDefinition {
            id: String::new(),
            name: legacy_definition.name.into(),
            ordinal: 0,
            trailing_code: legacy_definition.registry_tail[0],
            registry_suffix: legacy_definition.registry_tail[1..].to_vec().into(),
            section_offset: 0,
            source_entry: String::new(),
            source_offset: 0,
        },
        registry_reference_declaration: None,
    });
    assert_eq!(legacy.registry_storage_code, None);
    assert_eq!(legacy.registry_base_class, None);
    assert_eq!(legacy.registry_reference, None);
    assert_eq!(
        legacy.registry_suffix.as_slice(),
        &legacy_definition.registry_tail[1..]
    );
    assert_eq!(
        legacy
            .schema_fingerprint
            .map(cadmpeg_ir::native::bytes::NativeBytes::into_inner),
        None
    );

    let complete_definition = crate::om::TypeDefinition {
        offset: 0,
        name: "UGS::FEATURE_RECORD",
        registry_tail: &[
            0x38, 0x05, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x02,
        ],
    };
    let complete = super::ClassDefinitionWire::from(super::ClassDefinition {
        definition: super::RegistryDefinition {
            id: String::new(),
            name: complete_definition.name.into(),
            ordinal: 0,
            trailing_code: complete_definition.registry_tail[0],
            registry_suffix: complete_definition.registry_tail[1..].to_vec().into(),
            section_offset: 0,
            source_entry: String::new(),
            source_offset: 0,
        },
        registry_reference_declaration: None,
    });
    assert_eq!(complete.registry_storage_code, Some(0x38));
    assert_eq!(complete.registry_base_class, Some(0x05));
    assert_eq!(complete.registry_reference, Some(0x02));
    assert_eq!(
        complete
            .schema_fingerprint
            .map(cadmpeg_ir::native::bytes::NativeBytes::into_inner),
        Some([0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80])
    );
}

#[test]
fn an_arrangement_table_that_breaks_a_rule_is_given_up() {
    for table in [
        "<Arrangements><Arrangement",
        r#"<Other><Arrangement Default="YES" Name="Model"/></Other>"#,
        r#"<Arrangements><Set Default="YES" Name="Model"/></Arrangements>"#,
        r#"<Arrangements><Arrangement Default="YES"/></Arrangements>"#,
        r#"<Arrangements><Arrangement Default="yes" Name="Model"/></Arrangements>"#,
        r#"<Arrangements><Arrangement Default="YES" Name="A"/><Arrangement Default="NO" Name="A"/></Arrangements>"#,
        r#"<Arrangements><Arrangement Default="YES" Name="A"/><Arrangement Default="YES" Name="B"/></Arrangements>"#,
    ] {
        let result = decode_prt(crate::test_support::test_prt::prt_with_arrangement_table(
            table.as_bytes(),
        ));
        assert!(result.ir().design.arrangements.is_empty(), "{table}");
        assert_eq!(result.ir().geometry.bodies.len(), 1, "{table}");
        let given_up = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.message.contains("The part states no arrangement"))
            .map(|loss| &loss.code)
            .collect::<Vec<_>>();
        assert_eq!(
            given_up,
            [&cadmpeg_ir::unknown::part::record_unreadable_kind()],
            "{table}"
        );
    }

    let empty = decode_prt(crate::test_support::test_prt::prt_with_arrangement_table(
        b"<Arrangements/>",
    ));
    assert!(empty
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != cadmpeg_ir::unknown::part::record_unreadable_kind()));
}

#[test]
fn nx_neutral_active_configuration_requires_the_exact_attribute_join() {
    for active_name in [None, Some("Other")] {
        let result = decode_prt(prt_with_arrangement_attribute(active_name));
        let native = nx_arena::<super::Configuration>(result.ir(), "configurations");
        assert!(native[0].is_default);
        assert!(result
            .ir()
            .design
            .scopes
            .iter()
            .all(|scope| scope.active_arrangements.is_empty()));
    }
}
mod material_and_external_records;

mod expression_graph;
