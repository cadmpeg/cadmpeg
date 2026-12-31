// SPDX-License-Identifier: Apache-2.0

mod spatial;

use super::face_property_is_admitted;
use crate::feature::tests::{reference_list, segment, test_header};
use crate::feature::{
    PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily, PmDcPatternFamily,
    PmDcPatternFeaturePayload, CIRCULAR_PATTERN_FEATURE_TYPE, FACE_COLLECTION_TYPE,
};
use crate::native::ufrx::{UfrxParsedPrefix, UfrxRecord};
use crate::pmdc::class_offsets::FACE_ITEM_TYPE;
use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcReferenceList, PmDcU32List};
use crate::record_identity::{Located, RecordTypeId};
use cadmpeg_core::serde_erase::json;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn property(kind: &PmDcFeaturePropertyKind, type_id: [u8; 16]) -> TestResult<PmDcFeatureProperty> {
    Ok(json::from_value(cadmpeg_core::json!({
        "id": "inventor:pmdc:feature-property#generated-0",
        "segment_token": "generated",
        "record_ordinal": 0,
        "type_id": crate::pmdc::type_id_string(type_id),
        "save_version_major": 19,
        "header": {
            "header_value": 0,
            "header_id": 0,
            "next": PmDcReference::from_packed(0),
            "flags": 0,
            "context": PmDcReference::from_packed(0),
            "source_index": 0
        },
        "kind": kind
    }))?)
}

fn face_item(marker: u16, values: &[u32]) -> TestResult<PmDcFeatureProperty> {
    property(
        &PmDcFeaturePropertyKind::FaceItem {
            index_references: PmDcU32List::new(
                marker,
                (!values.is_empty())
                    .then_some(PmDcListMetadata::U32([u32::try_from(values.len())?, 0])),
                values.to_vec(),
            )
            .ok_or("invalid face-selection fixture list")?,
        },
        FACE_ITEM_TYPE,
    )
}

fn face_collection(marker: u16, references: &[u32]) -> TestResult<PmDcFeatureProperty> {
    property(
        &PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FaceCollection,
            items: PmDcReferenceList::new(
                marker,
                (!references.is_empty())
                    .then_some(PmDcListMetadata::U32([u32::try_from(references.len())?, 0])),
                references
                    .iter()
                    .copied()
                    .map(PmDcReference::from_packed)
                    .collect(),
            )
            .ok_or("invalid face-selection fixture list")?,
        },
        FACE_COLLECTION_TYPE,
    )
}

#[test]
fn face_items_require_their_record_type_and_type_two_indices() -> TestResult {
    let valid = face_item(2, &[0, 0x8000_0001, u32::MAX])?;
    assert!(face_property_is_admitted(&valid, |_| None));
    let wire = json::to_value(&valid)?;
    let restored: PmDcFeatureProperty = json::from_value(wire.clone())?;
    assert_eq!(json::to_value(restored)?, wire);
    assert!(face_property_is_admitted(&face_item(2, &[])?, |_| None));
    assert!(!face_property_is_admitted(&face_item(3, &[1])?, |_| None));
    let wrong_type = property(&valid.kind, FACE_COLLECTION_TYPE)?;
    assert!(!face_property_is_admitted(&wrong_type, |_| None));
    let wrong_kind = property(
        &PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: false,
        },
        FACE_ITEM_TYPE,
    )?;
    assert!(!face_property_is_admitted(&wrong_kind, |_| None));
    Ok(())
}

#[test]
fn face_collections_require_decoded_face_items() -> TestResult {
    let valid_item = face_item(2, &[0x8000_0001])?;
    let valid_collection = face_collection(2, &[0x8000_0001])?;
    let resolves = |ordinal| (ordinal == 0).then_some(&valid_item);
    assert!(face_property_is_admitted(&valid_collection, resolves));
    assert!(face_property_is_admitted(&face_collection(2, &[])?, |_| {
        None
    }));
    assert!(!face_property_is_admitted(&valid_collection, |_| None));
    for collection in [
        face_collection(2, &[0])?,
        face_collection(2, &[2])?,
        face_collection(3, &[1])?,
    ] {
        assert!(!face_property_is_admitted(&collection, resolves));
    }
    let empty_item = face_item(2, &[])?;
    assert!(face_property_is_admitted(&valid_collection, |_| Some(
        &empty_item
    )));
    let invalid_items = [
        face_item(3, &[1])?,
        property(&valid_item.kind, FACE_COLLECTION_TYPE)?,
        property(
            &PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: false,
            },
            FACE_ITEM_TYPE,
        )?,
    ];
    for item in &invalid_items {
        assert!(!face_property_is_admitted(&valid_collection, |_| Some(
            item
        )));
    }
    let wrong_type = property(&valid_collection.kind, FACE_ITEM_TYPE)?;
    assert!(!face_property_is_admitted(&wrong_type, resolves));
    Ok(())
}

fn empty_data() -> super::NativeData {
    super::NativeData::empty()
}

fn thread_data() -> TestResult<super::NativeData> {
    let mut data = empty_data();
    let null_reference = PmDcReference::from_packed(0);
    let header = crate::pmdc::PmDcContentHeader {
        header_value: 0,
        header_id: 0,
        next: null_reference,
        flags: 0,
        flags_extension: None,
        context: null_reference,
        source_index: 0,
        stamps: Vec::new(),
    };
    let properties = [
        face_collection(2, &[2])?,
        face_item(2, &[0x8000_0001])?,
        property(
            &PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: false,
            },
            crate::feature::BOOLEAN_TYPE,
        )?,
        property(
            &PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::EdgeCollection,
                items: PmDcReferenceList::new(2, None, Vec::new())
                    .ok_or("invalid feature fixture list")?,
            },
            crate::pmdc::inventor_id(0x9087_4d51),
        )?,
        property(
            &PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FeatureDimensions,
                items: PmDcReferenceList::new(2, None, Vec::new())
                    .ok_or("invalid feature fixture list")?,
            },
            [
                0x71, 0xf2, 0x3e, 0xd8, 0xd2, 0x11, 0x50, 0x94, 0xa0, 0x00, 0x49, 0x80, 0x36, 0x03,
                0xc8, 0xc9,
            ],
        )?,
    ];
    for (property, ordinal) in properties.into_iter().zip([0, 1, 2, 3, 5]) {
        data.pm_dc_feature_properties
            .push(crate::record_identity::Located::new(
                (*property).clone(),
                property.identity.type_id.clone(),
                cadmpeg_ir::identity_key!("generated"),
                ordinal,
            ));
    }
    let slots = PmDcReferenceList::new(
        2,
        Some(PmDcListMetadata::U32([9, 0])),
        [1, 3, 3, 7, 8, 4, 3, 3, 6]
            .into_iter()
            .map(PmDcReference::from_packed)
            .collect(),
    )
    .ok_or("invalid Thread property fixture list")?;
    data.pm_dc_features
        .push(json::from_value(cadmpeg_core::json!({
            "id": "inventor:pmdc:feature#generated-4",
            "segment_token": "generated", "record_ordinal": 4,
            "type_id": "914d8790d011f8d10008cabc0663dc09",
            "save_version_major": 19, "header": header,
            "state": 69, "outline_value": 0, "properties": slots, "value": 0
        }))?);
    data.pm_dc_feature_labels.push(
        json::from_value(cadmpeg_core::json!({
            "id": "inventor:pmdc:feature-label#generated-8",
            "segment_token": "generated", "record_ordinal": 8,
            "type_id": "2ba4482bd2115864600074b79b49ebb0",
            "save_version_major": 19,
            "header": {
                "header_value": 0, "header_id": 0, "values": [0, 0],
                "owner": PmDcReference::from_packed(5), "parent": null_reference, "next": null_reference
            },
            "index": 1,
            "participants": PmDcReferenceList::new(2, None, Vec::new()).ok_or("invalid feature fixture list")?,
            "name": "", "class_id": crate::feature::THREAD_CLASS_ID
        }))
        ?,
    );
    for ordinal in [6, 7] {
        data.pm_dc_parameters
            .push(crate::record_identity::Located::new(
                crate::design::PmDcParameterPayload {
                    save_version_major: 19,
                    header: header.clone(),
                    name: String::new(),
                    name_value: 0,
                    unit: null_reference,
                    formula: null_reference,
                    nominal_value: cadmpeg_ir::scalar::FiniteReal::ZERO,
                    model_value: cadmpeg_ir::scalar::FiniteReal::ZERO,
                    tolerance: 0,
                    terminal_value: 0,
                },
                crate::record_identity::RecordTypeId::from_bytes(crate::pmdc::inventor_id(
                    0x9087_4d26,
                )),
                cadmpeg_ir::identity_key!("generated"),
                ordinal,
            ));
    }
    for identity in data
        .pm_dc_features
        .iter()
        .map(|record| &record.identity)
        .chain(
            data.pm_dc_feature_properties
                .iter()
                .map(|record| &record.identity),
        )
        .chain(
            data.pm_dc_feature_labels
                .iter()
                .map(|record| &record.identity),
        )
        .chain(data.pm_dc_parameters.iter().map(|record| &record.identity))
    {
        data.records.push(json::from_value(cadmpeg_core::json!({
            "id": format!("inventor:rse:record#generated-{}", identity.record_ordinal),
            "token": "generated", "ordinal": identity.record_ordinal,
            "selector": 0, "type_index": 0, "type_id": identity.type_id.as_str(),
            "payload_offset": 0, "payload_len": 0, "payload_sha256": "0".repeat(64),
            "trailing_payload_len": 0, "trailer_len": 0, "trailer_sha256": "0".repeat(64)
        }))?);
    }
    Ok(data)
}

#[test]
fn native_loft_and_sweep_slots_are_checked_without_a_neutral_feature() -> TestResult {
    for class in [
        "05daba90d111386100080bbd0663dc09",
        "e0ef542fd111340900084eba32a3dc09",
        "808b00afd41140881000fca5bba647b5",
    ] {
        let mut data = thread_data()?;
        let mut label = json::to_value(&data.pm_dc_feature_labels[0])?;
        label["class_id"] = cadmpeg_core::json!(class);
        data.pm_dc_feature_labels[0] = json::from_value(label)?;
        for (reference, invalid) in [(0, false), (1, true)] {
            let source = &data.pm_dc_features[0];
            let mut payload = (**source).clone();
            payload.properties = PmDcReferenceList::new(
                2,
                Some(PmDcListMetadata::U32([1, 0])),
                vec![PmDcReference::from_packed(reference)],
            )
            .ok_or("invalid slot fixture")?;
            data.pm_dc_features[0] = crate::record_identity::Located::new(
                payload,
                source.identity.type_id.clone(),
                source.identity.segment_token.clone(),
                source.identity.record_ordinal,
            );
            let mut findings = Vec::new();
            super::validate_features(
                &data,
                &super::StoredTypes::new(&data.records),
                &mut findings,
            );
            assert_eq!(findings.len(), usize::from(invalid));
            if invalid {
                assert_eq!(
                    findings[0].message,
                    "Inventor loft or sweep property slot has an invalid record type"
                );
            }
        }
    }
    Ok(())
}

fn sketch_point(
    version: u8,
    ordinal: u32,
    tail: serde_json::Value,
) -> TestResult<crate::sketch::PmDcSketchEntity> {
    let serde_json::Value::Object(tail) = tail else {
        return Err("point tail".into());
    };
    let list = cadmpeg_core::json!({"marker": 2, "metadata": null, "references": []});
    let mut kind = cadmpeg_core::json!({
        "form": "point", "position": [0.0, 0.0], "endpoint_of": list, "center_of": list
    });
    kind.as_object_mut().ok_or("point kind")?.extend(tail);
    let mut payload: crate::sketch::PmDcSketchEntityPayload =
        json::from_value(cadmpeg_core::json!({
            "save_version_major": version,
            "header": {
                "header_value": 0, "header_id": 0, "next": PmDcReference::from_packed(0),
                "flags": 0, "context": PmDcReference::from_packed(0), "source_index": 0
            },
            "entity_flags": 0, "sketch": PmDcReference::from_packed(0),
            "kind": {
                "form": "point", "position": [0.0, 0.0],
                "endpoint_of": list, "center_of": list, "state": null, "associations": null
            }
        }))?;
    payload.kind = json::from_value(kind)?;
    Ok(crate::record_identity::Located::new(
        payload,
        crate::record_identity::RecordTypeId::try_from(
            "35df52ced011d0d20008ccbc0663dc09".to_owned(),
        )?,
        cadmpeg_ir::identity_key!("generated"),
        ordinal,
    ))
}

fn paired_tail(operands: [u32; 2]) -> serde_json::Value {
    cadmpeg_core::json!({
        "state": 2, "associations": null,
        "paired": {
            "scalar_metadata": [2, 0], "scalars": [0.25, 0.75],
            "operand_metadata": [2, 7], "operands": operands.map(PmDcReference::from_packed)
        }
    })
}

fn sketch_records(data: &mut super::NativeData) -> TestResult {
    for entity in &data.pm_dc_sketch_entities {
        let ordinal = entity.identity.record_ordinal;
        data.records.push(json::from_value(cadmpeg_core::json!({
            "id": format!("inventor:rse:record#generated-{ordinal}"),
            "token": "generated", "ordinal": ordinal, "selector": 0, "type_index": 0,
            "type_id": entity.identity.type_id.as_str(),
            "payload_offset": 0, "payload_len": 0, "payload_sha256": "",
            "trailing_payload_len": 0, "trailer_len": 0, "trailer_sha256": ""
        }))?);
    }
    Ok(())
}

fn sketch_findings(data: &super::NativeData) -> Vec<cadmpeg_ir::report::check::Finding> {
    let mut findings = Vec::new();
    super::validate_sketches(data, &super::StoredTypes::new(&data.records), &mut findings);
    findings
}

#[test]
fn paired_point_operands_require_sketch_entities_in_the_same_carrier() -> TestResult {
    for operands in [[2, 3], [0x8000_0002, 0x8000_0003]] {
        let mut data = empty_data();
        data.pm_dc_sketch_entities
            .push(sketch_point(25, 0, paired_tail(operands))?);
        for ordinal in [1, 2] {
            data.pm_dc_sketch_entities.push(sketch_point(
                25,
                ordinal,
                cadmpeg_core::json!({"state": null, "associations": null}),
            )?);
        }
        sketch_records(&mut data)?;
        assert!(sketch_findings(&data).is_empty());
        let nonentity_type = "114d8790d011f8d10008cabc0663dc09";
        data.pm_dc_sketch_entities[2].identity.type_id =
            crate::record_identity::RecordTypeId::try_from(nonentity_type.to_owned())?;
        data.records[2].type_id = nonentity_type.into();
        assert_eq!(sketch_findings(&data).len(), 1);
        data.pm_dc_sketch_entities.pop();
        data.records[2].type_id = "114d8790d011f8d10008cabc0663dc09".into();
        assert_eq!(sketch_findings(&data).len(), 1);
        data.pm_dc_sketch_entities[0] = sketch_point(25, 0, paired_tail([0, 2]))?;
        assert_eq!(sketch_findings(&data).len(), 1);
        data.pm_dc_sketch_entities[0] = sketch_point(25, 0, paired_tail([2, 4]))?;
        assert_eq!(sketch_findings(&data).len(), 2);
        data.pm_dc_sketch_entities[0] = sketch_point(25, 0, paired_tail([2, 3]))?;
        data.records[2].token = "other".into();
        assert_eq!(sketch_findings(&data).len(), 2);
    }
    Ok(())
}

#[test]
fn native_validation_checks_point_tail_save_version() -> TestResult {
    let list = cadmpeg_core::json!({"marker": 2, "metadata": null, "references": []});
    for version in [23, 24, 25, 31] {
        for (tail, valid) in [
            (
                cadmpeg_core::json!({"state": null, "associations": null}),
                true,
            ),
            (
                cadmpeg_core::json!({"state": 0, "associations": list}),
                version < 24,
            ),
            (
                cadmpeg_core::json!({"state": 0, "associations": list, "links": list}),
                version >= 24,
            ),
            (
                cadmpeg_core::json!({"state": 2, "associations": list}),
                version < 24,
            ),
            (paired_tail([1, 1]), version >= 24),
        ] {
            let mut data = empty_data();
            data.pm_dc_sketch_entities
                .push(sketch_point(version, 0, tail)?);
            sketch_records(&mut data)?;
            assert_eq!(
                sketch_findings(&data).is_empty(),
                valid,
                "version {version}"
            );
        }
    }
    Ok(())
}

mod non_geometric;

fn presentation_findings(data: &super::NativeData) -> Vec<String> {
    let mut findings = Vec::new();
    super::validate_presentation(
        &cadmpeg_ir::document::CadIr::empty(),
        data,
        &super::StoredTypes::new(&data.records),
        &mut findings,
    );
    findings
        .into_iter()
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn compact_presentation_references_count_stored_records() -> TestResult {
    for (version, references, unresolved) in [
        (10_u8, [1_u32, 2], 0_usize),
        (13, [2, 3], 0),
        (10, [2, 4], 1),
        (16, [1, 2], 1),
    ] {
        let mut data = empty_data();
        for (ordinal, type_id) in [
            (0_u32, "11111111111111111111111111111111"),
            (3, "22222222222222222222222222222222"),
            (7, "0786eb48d2110c076000f99ac5361ab0"),
        ] {
            data.records.push(json::from_value(cadmpeg_core::json!({
                "id": format!("inventor:rse:record#graphics-{ordinal}"),
                "token": "graphics", "ordinal": ordinal, "selector": 0, "type_index": 0,
                "type_id": type_id,
                "payload_offset": 0, "payload_len": 0, "payload_sha256": "",
                "trailing_payload_len": 0, "trailer_len": 0, "trailer_sha256": ""
            }))?);
        }
        data.pm_graphics_style_collections
            .push(json::from_value(cadmpeg_core::json!({
                "id": "inventor:presentation:graphics-style-collection#graphics-7",
                "segment_token": "graphics", "record_ordinal": 7,
                "segment_version_major": version,
                "style_references": references,
                "style_reference_qualifiers": [false, false],
                "list_metadata": [2, 0]
            }))?);
        let findings = presentation_findings(&data);
        assert_eq!(
            findings.len(),
            unresolved,
            "{version} {references:?}: {findings:?}"
        );
    }
    Ok(())
}

fn segment_meta(token: &str, segment_id: &str, major: u8) -> crate::native::SegmentMetaRecord {
    crate::native::SegmentMetaRecord {
        id: format!("inventor:rse:segment-meta#{token}"),
        token: token.to_owned(),
        version: 8,
        kind: "am_dc".to_owned(),
        display_name: String::new(),
        segment_id: segment_id.to_owned(),
        header_values: [0, 0, 0, 0, 0x0302, u16::from(major), 0, 0],
        state_words: [0; 3],
        created: String::new(),
        modified: String::new(),
        body_form: 1,
        expanded_body_len: 0,
        expanded_body_sha256: String::new(),
        table_prefix: [0; 7],
        block_count: 0,
        type_count: 0,
        terminal_id: String::new(),
    }
}

fn registry_entry(ordinal: u32, segment_id: &str) -> crate::native::SegmentRegistryRecord {
    crate::native::SegmentRegistryRecord {
        id: format!("inventor:rse:registry-entry#{ordinal}"),
        ordinal,
        display_name: String::new(),
        segment_id: segment_id.to_owned(),
        revision_id: String::new(),
        type_name: String::new(),
        object_count: 0,
        node_count: 0,
    }
}

#[test]
fn segment_majors_come_from_metadata_that_joins_one_registry_entry() {
    let mut data = empty_data();
    data.metadata = vec![
        segment_meta("old", "a", 15),
        segment_meta("current", "b", 31),
        segment_meta("twice", "c", 14),
        segment_meta("absent", "d", 13),
    ];
    data.registry = vec![
        registry_entry(0, "a"),
        registry_entry(1, "b"),
        registry_entry(2, "c"),
        registry_entry(3, "c"),
    ];
    let majors = super::segment_majors(&data);
    assert_eq!(majors.len(), 2);
    assert_eq!(majors.get("old"), Some(&15));
    assert_eq!(majors.get("current"), Some(&31));
}

#[test]
fn a_record_type_resolves_by_its_paged_index() -> TestResult {
    let record = |type_index: u32, type_id: &str| {
        json::from_value::<crate::native::RseRecordRecord>(cadmpeg_core::json!({
            "id": "inventor:rse:record#segment-1", "token": "segment", "ordinal": 1,
            "selector": 0x20c, "type_index": type_index, "type_id": type_id,
            "payload_offset": 0, "payload_len": 0, "payload_sha256": "0",
            "trailing_payload_len": 0, "trailer_len": 0, "trailer_sha256": "0"
        }))
    };
    let meta = |index: u32, type_id: &str| crate::native::MetaTypeRecord {
        id: format!("inventor:rse:meta-type#segment-{index}"),
        token: "segment".into(),
        index,
        type_id: type_id.into(),
        fields: [(0, 0); 2],
    };
    let count = |data: &super::NativeData, message: &str| {
        let mut findings = Vec::new();
        super::validate_segments(data, &mut findings);
        findings
            .iter()
            .filter(|finding| finding.message.contains(message))
            .count()
    };
    let unresolved = "does not resolve in its metadata table";
    let unfollowed = "type index does not follow its selector";
    let mut data = empty_data();
    data.meta_types = (0..300)
        .map(|index| match index {
            12 => meta(index, "low"),
            268 => meta(index, "paged"),
            _ => meta(index, "other"),
        })
        .collect();
    data.records = vec![record(268, "paged")?];
    assert_eq!((count(&data, unresolved), count(&data, unfollowed)), (0, 0));
    data.records = vec![record(268, "low")?];
    assert_eq!((count(&data, unresolved), count(&data, unfollowed)), (1, 0));
    data.records = vec![record(12, "low")?];
    assert_eq!((count(&data, unresolved), count(&data, unfollowed)), (0, 1));
    data.meta_types.truncate(268);
    assert_eq!((count(&data, unresolved), count(&data, unfollowed)), (0, 0));
    Ok(())
}

/// The findings on the joins of a document. A reference is its state word and
/// its declared count, and has an id from 1. An occurrence is its reference id
/// and whether it has an `AmDc` record.
fn join_findings(
    document_kind: &str,
    references: &[(u16, u32)],
    occurrences: &[(u32, bool)],
) -> TestResult<Vec<String>> {
    let unread = UnreadEntries {
        count: 0,
        records: 0,
    };
    join_findings_of(document_kind, references, &[], occurrences, unread)
}

fn occurrence_record(id: u32) -> crate::native::AssemblyOccurrenceRecord {
    crate::native::AssemblyOccurrenceRecord {
        id: format!("inventor:assembly:occurrence#{id}"),
        occurrence: crate::native::AssemblyOccurrence {
            segment_token: "segment".into(),
            record_ordinal: id,
            header_value: 0,
            header_id: 0,
            next_reference: 0,
            flags: 0,
            owner_reference: 0,
            node_index: 0,
            state: [0, 0],
            ordinal_key: id,
            related_references: Vec::new(),
            child_reference: 0,
            occurrence_id: id,
        },
    }
}

/// The entries of an occurrence table after the one that ended its read.
#[derive(Clone, Copy)]
struct UnreadEntries {
    count: u64,
    /// The `AmDc` records that no read entry names.
    records: u32,
}

/// `members` are the member references after `references`: the id of the factory and the
/// occurrence count of each.
fn join_findings_of(
    document_kind: &str,
    references: &[(u16, u32)],
    members: &[(u32, u32)],
    occurrences: &[(u32, bool)],
    unread: UnreadEntries,
) -> TestResult<Vec<String>> {
    let mut external_references = Vec::new();
    let plain = references
        .iter()
        .map(|(state, count)| (*state, *count, None));
    let members = members
        .iter()
        .map(|(factory, count)| (0, *count, Some(*factory)));
    for (reference_id, (state, occurrence_count, factory)) in (1..).zip(plain.chain(members)) {
        let mut reference = cadmpeg_core::json!({
            "id": format!("inventor:ufrx:external-reference#{reference_id}"),
            "ordinal": reference_id,
            "path": "part.ipt",
            "library_id": 0,
            "library_name": "",
            "display_name": "",
            "state_groups": [],
            "state": [state, 0],
            "database_id": "0".repeat(32),
            "reference_id": reference_id,
            "occurrence_count": occurrence_count,
            "version": 0,
            "flags": 0
        });
        if let Some(factory) = factory {
            reference["member_row"] = "part-02".into();
            reference["member_value"] = factory.into();
        }
        external_references.push(json::from_value(reference)?);
    }
    let mut data = empty_data();
    let mut listed = Vec::new();
    for (id, (reference_id, recorded)) in (1_u32..).zip(occurrences) {
        listed.push(json::from_value(cadmpeg_core::json!({
            "id": format!("inventor:ufrx:occurrence#{id}"),
            "ordinal": id,
            "reference_id": reference_id,
            "occurrence_id": id,
            "occurrence_key": id,
            "header_value": 0,
            "header_padding_words": 0,
            "record_len": 1,
            "record_sha256": "0".repeat(64)
        }))?);
        if *recorded {
            data.assembly_occurrences.push(occurrence_record(id));
        }
    }
    let records = (1_000..).take(usize::try_from(unread.records)?);
    data.assembly_occurrences
        .extend(records.map(occurrence_record));
    data.ufrx = UfrxRecord::ParsedPrefix(Box::new(UfrxParsedPrefix {
        id: "inventor:ufrx:state#root".into(),
        directory_id: 3,
        schema: 15,
        section_versions: Vec::new(),
        original_file_name: String::new(),
        caption: String::new(),
        representation: None,
        legacy_active_design_view: None,
        model_states: Vec::new(),
        levels_of_detail: Vec::new(),
        external_references,
        embedded_references: Vec::new(),
        occurrences: listed,
        unread_occurrence_count: std::num::NonZeroU64::new(unread.count),
        tail_len: 0,
        tail_sha256: "0".repeat(64).try_into()?,
    }));
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.source = Some(cadmpeg_ir::SourceMeta::classified(
        cadmpeg_core::dialect::DialectLayers::of(cadmpeg_core::dialect::DialectMatch::admitted(
            cadmpeg_core::dialect_id!("inventor:cfb3-rse31-meta8"),
        )),
        [(
            cadmpeg_core::nonblank_literal!("document_kind"),
            document_kind.to_owned(),
        )]
        .into(),
    ));
    let mut findings = Vec::new();
    let ufrx_joined = super::validate_ufrx(&ir, &data, &mut findings);
    super::validate_assembly(
        &crate::native::test_ctx(),
        &ir,
        &data,
        ufrx_joined,
        &mut findings,
    )?;
    Ok(findings
        .into_iter()
        .map(|finding| finding.message)
        .collect())
}

#[test]
fn an_occurrence_without_a_record_joins_a_reference_with_state_0x2000() -> TestResult {
    const BIT: u16 = 0x2000;
    let unresolved =
        "Inventor UFRxDoc occurrence does not resolve to its file and assembly records";
    let count = "Inventor external-reference occurrence count does not match its typed records";
    let sum = |declared: u32, stored: u32| {
        format!("Inventor external references declare {declared} occurrences, but the typed assembly table contains {stored}")
    };
    for (references, occurrences, expected) in [
        // The declared count of the reference is that of its occurrences.
        (vec![(0, 1), (BIT, 1)], vec![(1, true), (2, false)], vec![]),
        (
            vec![(0, 1), (BIT, 2)],
            vec![(1, true), (2, false)],
            vec![count.to_owned(), sum(2, 1)],
        ),
        (
            vec![(0, 1), (BIT, 2)],
            vec![(1, true)],
            vec![count.to_owned(), sum(3, 1)],
        ),
        (
            vec![(0, 1), (0, 1)],
            vec![(1, true), (2, false)],
            vec![unresolved.to_owned(), sum(2, 1)],
        ),
        (
            vec![(0, 1), (BIT, 0)],
            vec![(1, true), (2, false)],
            vec![count.to_owned()],
        ),
        // An occurrence that names no reference has a record or none.
        (vec![(0, 1)], vec![(0, false), (1, true)], vec![]),
        (vec![(0, 1)], vec![(0, true), (1, true)], vec![]),
        (
            vec![(0, 2)],
            vec![(0, true), (1, true)],
            vec![count.to_owned(), sum(3, 2)],
        ),
        // One of two occurrences of a reference has a record.
        (vec![(BIT, 2)], vec![(1, true), (1, false)], vec![]),
        (
            vec![(BIT, 1)],
            vec![(1, true), (1, false)],
            vec![count.to_owned(), sum(0, 1)],
        ),
        (
            vec![(BIT, 3)],
            vec![(1, true), (1, false)],
            vec![count.to_owned(), sum(2, 1)],
        ),
        // The count of a reference with a recorded occurrence stays checked.
        (vec![(BIT, 2)], vec![(1, true), (1, true)], vec![]),
        (
            vec![(BIT, 2)],
            vec![(1, true)],
            vec![count.to_owned(), sum(2, 1)],
        ),
        (
            vec![(0, 2)],
            vec![(1, true)],
            vec![count.to_owned(), sum(2, 1)],
        ),
        (
            vec![(0, 1), (0, 1)],
            vec![(1, true)],
            vec![count.to_owned(), sum(2, 1)],
        ),
    ] {
        let found = join_findings("assembly", &references, &occurrences)?;
        assert_eq!(found, expected, "{references:?} {occurrences:?}");
    }
    // A part stores no `AmDc` occurrence, and its counts stay checked.
    for (declared, expected) in [(1, vec![]), (2, vec![count.to_owned()])] {
        let found = join_findings("part", &[(BIT, declared)], &[(1, false)])?;
        assert_eq!(found, expected);
    }
    Ok(())
}

#[test]
fn a_factory_reference_counts_the_member_references_that_name_it() -> TestResult {
    let unresolved =
        "Inventor UFRxDoc occurrence does not resolve to its file and assembly records";
    let count = "Inventor external-reference occurrence count does not match its typed records";
    let sum = |declared: u32, stored: u32| {
        format!("Inventor external references declare {declared} occurrences, but the typed assembly table contains {stored}")
    };
    for (references, members, occurrences, expected) in [
        // The factory is reference 1, and the member after it is placed.
        (vec![(0, 1)], vec![(1, 1)], vec![(2, true)], vec![]),
        (
            vec![(0, 2)],
            vec![(1, 1), (1, 1)],
            vec![(2, true), (3, true)],
            vec![],
        ),
        // The document lists the factory too, with a record or without one.
        (
            vec![(0, 2)],
            vec![(1, 1)],
            vec![(2, true), (1, false)],
            vec![],
        ),
        (
            vec![(0, 2)],
            vec![(1, 1)],
            vec![(2, true), (1, true)],
            vec![],
        ),
        // The count is that of the members and the listed occurrences, no more and no less.
        (
            vec![(0, 2)],
            vec![(1, 1)],
            vec![(2, true)],
            vec![count.to_owned(), sum(2, 1)],
        ),
        (
            vec![(0, 1)],
            vec![(1, 1)],
            vec![(2, true), (1, false)],
            vec![count.to_owned()],
        ),
        (
            vec![(0, 0)],
            vec![(1, 1)],
            vec![(2, true)],
            vec![count.to_owned()],
        ),
        // A member of one factory does not count for another reference.
        (
            vec![(0, 1), (0, 1)],
            vec![(1, 1)],
            vec![(3, true), (2, false)],
            vec![unresolved.to_owned(), sum(2, 1)],
        ),
        // A member that names no reference, itself, or another member counts for none.
        (
            vec![(0, 1)],
            vec![(9, 1)],
            vec![(1, true), (2, true)],
            vec![],
        ),
        (
            vec![(0, 2)],
            vec![(9, 1)],
            vec![(1, true), (2, true)],
            vec![count.to_owned(), sum(3, 2)],
        ),
        (
            vec![(0, 1)],
            vec![(2, 2)],
            vec![(1, true), (2, true)],
            vec![count.to_owned(), sum(3, 2)],
        ),
        (
            vec![(0, 1)],
            vec![(3, 1), (1, 2)],
            vec![(2, true), (3, true)],
            vec![count.to_owned(), sum(3, 2)],
        ),
    ] {
        let found = join_findings_of(
            "assembly",
            &references,
            &members,
            &occurrences,
            UnreadEntries {
                count: 0,
                records: 0,
            },
        )?;
        assert_eq!(
            found, expected,
            "{references:?} {members:?} {occurrences:?}"
        );
    }
    Ok(())
}

#[test]
fn unread_table_entries_explain_the_gaps_of_the_declared_counts() -> TestResult {
    const BIT: u16 = 0x2000;
    let count = "Inventor external-reference occurrence count does not match its typed records";
    let sum = |declared: u32, stored: u32| {
        format!(
            "Inventor external references declare {declared} occurrences, but the typed assembly table contains {stored}"
        )
    };
    // Each occurrence of `listed` has an `AmDc` record. `more` counts the other `AmDc` records.
    for (references, listed, unread, more, expected) in [
        (vec![(0, 2)], vec![1], 1, 1, vec![]),
        (vec![(0, 2)], vec![1], 0, 1, vec![count.to_owned()]),
        (vec![(0, 2)], vec![1], 1, 0, vec![sum(2, 1)]),
        // One unread entry does not explain two gaps.
        (
            vec![(0, 2), (0, 1)],
            vec![1],
            1,
            2,
            vec![count.to_owned(), count.to_owned()],
        ),
        // The unread entry can be the only one of a reference with the state bit.
        (vec![(0, 1), (BIT, 1)], vec![1], 1, 0, vec![]),
        (vec![(0, 1), (BIT, 1)], vec![1], 1, 1, vec![]),
        (
            vec![(0, 1), (BIT, 1)],
            vec![1],
            0,
            1,
            vec![count.to_owned()],
        ),
        (vec![(0, 1), (BIT, 1)], vec![1], 9, 2, vec![sum(2, 3)]),
        // Its declared occurrences are all among the unread entries.
        (vec![(BIT, 2)], vec![], 1, 1, vec![count.to_owned()]),
        (vec![(BIT, 2)], vec![], 2, 2, vec![]),
        (
            vec![(BIT, 2), (BIT, 1)],
            vec![],
            1,
            1,
            vec![count.to_owned(), count.to_owned(), sum(3, 1)],
        ),
        (
            vec![(0, 2), (BIT, 1)],
            vec![1],
            1,
            2,
            vec![count.to_owned(), count.to_owned()],
        ),
        // The unread entry of a reference with the state bit can lack a record.
        (vec![(BIT, 2)], vec![1], 1, 1, vec![]),
        (vec![(BIT, 2)], vec![1], 1, 0, vec![]),
        (vec![(BIT, 2), (0, 2)], vec![1, 2], 2, 0, vec![sum(4, 2)]),
    ] {
        let occurrences = listed.iter().map(|id| (*id, true)).collect::<Vec<_>>();
        let found = join_findings_of(
            "assembly",
            &references,
            &[],
            &occurrences,
            UnreadEntries {
                count: unread,
                records: more,
            },
        )?;
        assert_eq!(found, expected, "{references:?} {listed:?} {unread} {more}");
    }
    // Two factories with one placed member each. The unread entry lists the second factory, and
    // it does not explain a gap of the first one too.
    for (first, expected) in [
        (1, vec![]),
        (2, vec![count.to_owned(), count.to_owned(), sum(4, 2)]),
    ] {
        let found = join_findings_of(
            "assembly",
            &[(BIT, first), (BIT, 2)],
            &[(1, 1), (2, 1)],
            &[(3, true), (4, true)],
            UnreadEntries {
                count: 1,
                records: 0,
            },
        )?;
        assert_eq!(found, expected, "count {first}");
    }
    Ok(())
}

fn circular_pattern_link_findings(word: PmDcReference) -> TestResult<usize> {
    let mut property_slots = vec![PmDcReference::from_packed(0); 6];
    property_slots.push(word);
    let pattern = Located::new(
        PmDcPatternFeaturePayload {
            save_version_major: 20,
            header: test_header(),
            state: -1,
            outline_value: 0,
            properties: reference_list(&[]),
            value: 0,
            participants: reference_list(&[5]),
            family: PmDcPatternFamily::Circular,
            property_slots,
            control: 0,
            extension_values: Vec::new(),
        },
        RecordTypeId::from_bytes(CIRCULAR_PATTERN_FEATURE_TYPE),
        segment(),
        20,
    );
    let mut data = super::NativeData::empty();
    for ordinal in [4, 20] {
        data.records.push(json::from_value(cadmpeg_core::json!({
            "id": format!("inventor:rse:record#generated-{ordinal}"),
            "token": "generated", "ordinal": ordinal, "selector": 0, "type_index": 0,
            "type_id": pattern.identity.type_id.as_str(),
            "payload_offset": 0, "payload_len": 0, "payload_sha256": "0".repeat(64),
            "trailing_payload_len": 0, "trailer_len": 0, "trailer_sha256": "0".repeat(64)
        }))?);
    }
    data.pm_dc_pattern_features.push(pattern);
    let mut findings = Vec::new();
    super::validate_features(
        &data,
        &super::StoredTypes::new(&data.records),
        &mut findings,
    );
    Ok(findings
        .iter()
        .filter(|finding| {
            finding.message == "Inventor PmDc pattern-feature record or reference does not resolve"
        })
        .count())
}

#[test]
fn a_circular_count_word_is_not_a_record_link() -> TestResult {
    let value = PmDcReference::new(8, false).ok_or("count word")?;
    let reference = PmDcReference::new(8, true).ok_or("record reference")?;
    assert_eq!(circular_pattern_link_findings(value)?, 0);
    assert_eq!(circular_pattern_link_findings(reference)?, 1);
    Ok(())
}

#[test]
fn distinct_native_defects_emit_distinct_rule_names() -> TestResult {
    let (ctx, token, mut ir) = empty_native_ir("part")?;
    let unknown = cadmpeg_ir::NativeUnknownRecord::new(cadmpeg_ir::ids::UnknownId::mint(
        "inventor:asm:unknown#dup",
    )?);
    ir.native
        .own_mut(token)
        .set_arena(&ctx, "unknowns", &[unknown.clone(), unknown])?;
    ir.native.own_mut(token).set_arena(
        &ctx,
        "body_native_keys",
        &[cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_asm::asm_format!("inventor"),
            ),
            record_index: 1,
            body: cadmpeg_ir::ids::BodyId::mint("inventor:geometry:body#missing")?,
            body_ordinal: 0,
            source_brep: None,
            asm_body_key: Some(7),
        }],
    )?;
    let findings = super::validate_native(&ctx, token, &ir)?;
    let rules = findings
        .iter()
        .map(|f| f.rule.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert!(
        rules.contains("inventor/validate.native-identity"),
        "expected native-identity finding, got {findings:?}"
    );
    assert!(
        rules.contains("inventor/validate.native-records"),
        "expected native-records finding, got {findings:?}"
    );

    let (ctx, token, mut missing) = empty_native_ir("part")?;
    missing
        .native
        .own_mut(token)
        .arenas_mut()
        .remove("segment_pairs");
    let arena_findings = super::validate_native(&ctx, token, &missing)?;
    assert!(
        arena_findings
            .iter()
            .any(|f| f.rule.as_str() == "inventor/validate.native-arenas"),
        "expected native-arenas finding, got {arena_findings:?}"
    );
    Ok(())
}

fn empty_native_ir(
    document_kind: &str,
) -> TestResult<(
    cadmpeg_core::decode::DecodeContext<'static>,
    cadmpeg_ir::native::NativeToken,
    cadmpeg_ir::document::CadIr,
)> {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.source = Some(cadmpeg_ir::SourceMeta::classified(
        cadmpeg_core::dialect::DialectLayers::of(cadmpeg_core::dialect::DialectMatch::admitted(
            cadmpeg_core::dialect_id!("inventor:cfb3-rse31-meta8"),
        )),
        [(
            cadmpeg_core::nonblank_literal!("document_kind"),
            document_kind.to_owned(),
        )]
        .into(),
    ));
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec);
    let ctx = crate::native::test_ctx();
    let namespace = ir.native.own_mut(token);
    for arena in super::ARENAS {
        match *arena {
            "protein" => namespace.set_arena(
                &ctx,
                arena,
                &[crate::native::protein::ProteinRecord::Absent {
                    id: "inventor:protein:state#absent".into(),
                }],
            )?,
            "ufrx" => namespace.set_arena(
                &ctx,
                arena,
                &[crate::native::ufrx::UfrxRecord::Absent {
                    id: "inventor:ufrx:state#absent".into(),
                }],
            )?,
            "active_carrier" => namespace.set_arena(
                &ctx,
                arena,
                &[crate::native::ActiveCarrierRecord::NotApplicable {
                    id: "inventor:kernel:active-carrier#none".into(),
                }],
            )?,
            _ => namespace.set_arena::<serde_json::Value>(&ctx, arena, &[])?,
        }
    }
    Ok((ctx, token, ir))
}

#[test]
fn validate_native_rejects_dangling_body_native_key() -> TestResult {
    let (ctx, token, mut ir) = empty_native_ir("part")?;
    ir.native.own_mut(token).set_arena(
        &ctx,
        "body_native_keys",
        &[cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_asm::asm_format!("inventor"),
            ),
            record_index: 1,
            body: cadmpeg_ir::ids::BodyId::mint("inventor:geometry:body#missing")?,
            body_ordinal: 0,
            source_brep: None,
            asm_body_key: Some(7),
        }],
    )?;
    let findings = super::validate_native(&ctx, token, &ir)?;
    assert!(
        findings
            .iter()
            .any(|f| f.message.contains("body-native-key")),
        "expected body-native-key finding, got {findings:?}"
    );
    Ok(())
}

#[test]
fn validate_native_rejects_invalid_am_dc_constraints_and_missing_flanges() -> TestResult {
    // 1. Malformed JSON fails NativeData::load with inventor/validate.native-arenas.
    let (ctx, token, mut ir) = empty_native_ir("part")?;
    ir.native.own_mut(token).set_arena(
        &ctx,
        "am_dc_constraints",
        &[cadmpeg_core::json!({
            "id": "inventor:amdc:constraint#bad",
            "invalid": true
        })],
    )?;
    let findings = super::validate_native(&ctx, token, &ir)?;
    assert!(
        findings.iter().any(|f| {
            f.rule.as_str() == "inventor/validate.native-arenas"
                && f.message.contains("am_dc_constraints")
        }),
        "expected native-arenas finding for invalid am_dc_constraints JSON, got {findings:?}"
    );

    // 2. Well-formed AssemblyConstraintRecord with no matching RSe record hits validate_history_and_am_dc.
    let (ctx, token, mut ir) = empty_native_ir("assembly")?;
    let valid_constraint = crate::native::AssemblyConstraintRecord {
        id: "inventor:amdc:constraint#seg-5".into(),
        segment_token: "seg".into(),
        record_ordinal: 5,
        type_id: crate::pmdc::type_id_string(crate::assembly::constraints::CONSTRAINT_NODE_TYPE),
        header_value: 0,
        header_id: 0,
        label_reference: 0,
        flags: 0,
        owner_reference: 0,
        index: 0,
        invariant: 0,
        group_reference: 0,
        kind: 0,
        sides: Vec::new(),
        holders: Vec::new(),
        status: 0,
        number: 0,
        bits: 0,
        suppressed: false,
        suffix_len: 0,
        suffix_sha256: "0".repeat(64),
    };
    ir.native
        .own_mut(token)
        .set_arena(&ctx, "am_dc_constraints", &[valid_constraint])?;
    let findings = super::validate_native(&ctx, token, &ir)?;
    assert!(
        findings.iter().any(|f| {
            f.check == cadmpeg_ir::report::check::Check::NativeLinks
                && f.entity.as_deref() == Some("inventor:amdc:constraint#seg-5")
        }),
        "expected validate_history_and_am_dc finding for missing RSe record, got {findings:?}"
    );

    // 3. Missing optional arena when readable source record exists.
    let (ctx, token, mut ir) = empty_native_ir("part")?;
    let mut meta = segment_meta("seg", "0".repeat(32).as_str(), 22);
    meta.kind = "pm_dc".to_owned();
    let record = cadmpeg_core::json!({
        "id": "inventor:rse:record#seg-0",
        "token": "seg",
        "ordinal": 0,
        "selector": 0,
        "type_index": 0,
        "type_id": crate::pmdc::type_id_string(crate::feature::sheet_metal::flange::TYPE),
        "payload_offset": 0,
        "payload_len": 0,
        "payload_sha256": "0".repeat(64),
        "trailing_payload_len": 0,
        "trailer_len": 0,
        "trailer_sha256": "0".repeat(64),
    });
    ir.native
        .own_mut(token)
        .set_arena(&ctx, "segment_meta", &[meta])?;
    ir.native
        .own_mut(token)
        .set_arena(&ctx, "rse_records", &[record])?;
    let findings = super::validate_native(&ctx, token, &ir)?;
    assert!(
        findings
            .iter()
            .any(|f| f.message.contains("pm_dc_sheet_metal_flanges")),
        "expected missing pm_dc_sheet_metal_flanges finding, got {findings:?}"
    );

    // 4. Drawing document with a parsed drawing segment but no drawing_* arenas.
    let (ctx, token, mut ir) = empty_native_ir("drawing")?;
    let seg_id = "1".repeat(32);
    let mut meta = segment_meta("seg", &seg_id, 22);
    meta.kind = "DlSheetDcSegmentType".to_owned();
    let mut reg = registry_entry(0, &seg_id);
    reg.type_name = "DlSheetDcSegmentType".to_owned();
    ir.native
        .own_mut(token)
        .set_arena(&ctx, "segment_registry", &[reg])?;
    ir.native
        .own_mut(token)
        .set_arena(&ctx, "segment_meta", &[meta])?;
    let findings = super::validate_native(&ctx, token, &ir)?;
    assert!(
        findings
            .iter()
            .any(|f| f.message.contains("omits drawing_* arenas")),
        "expected missing drawing_* arenas finding, got {findings:?}"
    );
    Ok(())
}

#[test]
fn validate_native_skips_am_dc_constraints_outside_epoch() -> TestResult {
    let record = cadmpeg_core::json!({
        "id": "inventor:rse:record#seg-0",
        "token": "seg",
        "ordinal": 0,
        "selector": 0,
        "type_index": 0,
        "type_id": crate::pmdc::type_id_string(crate::assembly::constraints::CONSTRAINT_NODE_TYPE),
        "payload_offset": 0,
        "payload_len": 0,
        "payload_sha256": "0".repeat(64),
        "trailing_payload_len": 0,
        "trailer_len": 0,
        "trailer_sha256": "0".repeat(64),
    });
    for saved_major in [None, Some(14_u8)] {
        let (ctx, token, mut ir) = empty_native_ir("assembly")?;
        let mut meta = segment_meta("seg", "0".repeat(32).as_str(), 22);
        meta.kind = "am_dc".to_owned();
        if let Some(major) = saved_major {
            let db = crate::native::DatabaseRecord {
                id: "inventor:rse:database#v0".into(),
                band: 0,
                database_id: "0".repeat(32),
                schema: 0,
                created_by: crate::native::VersionTupleRecord {
                    revision: 0,
                    minor: 0,
                    major,
                    state: String::new(),
                },
                created_filetime: 0,
                saved_by: crate::native::VersionTupleRecord {
                    revision: 0,
                    minor: 0,
                    major,
                    state: String::new(),
                },
                saved_filetime: 0,
                note: String::new(),
            };
            ir.native
                .own_mut(token)
                .set_arena(&ctx, "databases", &[db])?;
        }
        ir.native
            .own_mut(token)
            .set_arena(&ctx, "segment_meta", &[meta])?;
        ir.native
            .own_mut(token)
            .set_arena(&ctx, "rse_records", std::slice::from_ref(&record))?;
        let findings = super::validate_native(&ctx, token, &ir)?;
        assert!(
            findings
                .iter()
                .all(|f| !f.message.contains("am_dc_constraints")),
            "expected no am_dc_constraints finding for saved_major={saved_major:?}, got {findings:?}"
        );
    }
    Ok(())
}

#[test]
fn validate_native_skips_unsupported_thread_definition_version() -> TestResult {
    let (ctx, token, mut ir) = empty_native_ir("part")?;
    let mut meta = segment_meta("seg", "0".repeat(32).as_str(), 13);
    meta.kind = "pm_dc".to_owned();
    let record = cadmpeg_core::json!({
        "id": "inventor:rse:record#seg-0",
        "token": "seg",
        "ordinal": 0,
        "selector": 0,
        "type_index": 0,
        "type_id": crate::pmdc::type_id_string(crate::feature::thread::TYPE),
        "payload_offset": 0,
        "payload_len": 0,
        "payload_sha256": "0".repeat(64),
        "trailing_payload_len": 0,
        "trailer_len": 0,
        "trailer_sha256": "0".repeat(64),
    });
    ir.native
        .own_mut(token)
        .set_arena(&ctx, "segment_meta", &[meta])?;
    ir.native
        .own_mut(token)
        .set_arena(&ctx, "rse_records", &[record])?;
    let findings = super::validate_native(&ctx, token, &ir)?;
    assert!(
        findings
            .iter()
            .all(|f| !f.message.contains("pm_dc_thread_definitions")),
        "expected no pm_dc_thread_definitions finding for v13 segment, got {findings:?}"
    );
    Ok(())
}

#[test]
fn validate_native_does_not_emit_duplicate_state_admission_errors() -> TestResult {
    let (ctx, token, mut ir) = empty_native_ir("part")?;
    let scope = cadmpeg_ir::ids::ProductDefinitionId::mint("inventor:product:definition#part")?;
    let id = cadmpeg_ir::design::ids::EvaluationId::mint("inventor:test:evaluation#a")?;
    ir.design
        .scopes
        .push(cadmpeg_ir::design::scope::DesignScope::new(scope.clone()));
    ir.design
        .evaluations
        .push(cadmpeg_ir::design::evaluation::Evaluation {
            content: Some(cadmpeg_ir::design::evaluation::StateContent {
                base: cadmpeg_ir::design::evaluation::StateBase::Evaluation(id.clone()),
                delta: cadmpeg_ir::design::evaluation::StateDelta::default(),
            }),
            ..cadmpeg_ir::design::evaluation::Evaluation::new(
                id,
                scope,
                cadmpeg_ir::design::refs::Evaluated::State(
                    cadmpeg_ir::design::refs::Position::Start(
                        cadmpeg_ir::design::ids::ContainerId::mint(
                            "inventor:design:container#part",
                        )?,
                    ),
                ),
                cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
            )
        });
    let findings = super::validate_native(&ctx, token, &ir)?;
    assert!(
        findings
            .iter()
            .all(|f| f.rule.as_str() != "inventor/design_v11.state-admission"),
        "validate_native must not duplicate neutral Check::Design state checks: {findings:?}"
    );
    Ok(())
}
