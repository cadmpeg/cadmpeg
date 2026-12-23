// SPDX-License-Identifier: Apache-2.0
//! Persistent Rhino definition, occurrence, and external-reference graph.

use cadmpeg_core::text::lower_hex;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::GivenUpPart;
use serde::Serialize;

use crate::container::Scan;
use crate::instances::{DefinitionKind, LinkSource, UnitDetail};
use crate::settings::UnitBinding;
use crate::wire::Uuid;

/// The root definition: the model the file holds at its top.
pub(crate) fn root_definition_id() -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

#[derive(Debug, Serialize)]
struct DefinitionRecord<'a> {
    id: String,
    source_offset: u64,
    source_uuid: String,
    archive_index: Option<i32>,
    name: String,
    description: String,
    url: String,
    url_tag: String,
    kind: DefinitionKind,
    member_object_ids: Vec<String>,
    #[serde(flatten)]
    units: &'a UnitDetail,
    linked_depth: i32,
    linked_component_appearance: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    external_reference: Option<String>,
    links: Vec<String>,
}

#[derive(Debug, Serialize)]
struct OccurrenceRecord {
    id: String,
    source_offset: u64,
    source_uuid: String,
    definition_uuid: String,
    #[serde(flatten)]
    transform: OccurrenceTransform,
    parent_definition_uuids: Vec<String>,
    name: String,
    visible: bool,
    links: Vec<String>,
}

/// A native placement retains source units when physical conversion is unavailable.
#[derive(Debug, Serialize)]
#[serde(tag = "transform_units", content = "transform")]
enum OccurrenceTransform {
    #[serde(rename = "millimeter")]
    Millimeters(#[serde(serialize_with = "transform_rows")] Transform),
    #[serde(rename = "source_length_unit")]
    Source(#[serde(serialize_with = "transform_rows")] Transform),
}

fn transform_rows<S: serde::Serializer>(
    transform: &Transform,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    transform.rows().serialize(serializer)
}

impl OccurrenceTransform {
    fn from_source(source: Transform, binding: UnitBinding) -> Self {
        match binding {
            UnitBinding::Millimeters(scale) => crate::instances::scale_translation(source, scale)
                .map_or(Self::Source(source), Self::Millimeters),
            UnitBinding::Native | UnitBinding::Unavailable => Self::Source(source),
        }
    }
}

#[derive(Debug, Serialize)]
struct ExternalReferenceRecord {
    id: String,
    definition_uuid: String,
    full_path: String,
    relative_path: String,
    relative_path_preferred: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    byte_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hash_time: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_time: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name_sha1: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_sha1: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path_status: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    embedded_file_uuid: Option<String>,
    links: Vec<String>,
}

fn definition_id(id: Uuid) -> String {
    format!("rhino:product:definition#{id}")
}

fn external_id(id: Uuid) -> String {
    format!("rhino:product:external#{id}")
}

fn external_record(definition_uuid: Uuid, link: &LinkSource) -> Option<ExternalReferenceRecord> {
    if matches!(link, LinkSource::None) {
        return None;
    }
    let definition = definition_id(definition_uuid);
    let links = vec![definition];
    let (full_path, relative_path, relative_path_preferred) = match link {
        LinkSource::None => return None,
        LinkSource::Structured(value) => {
            return Some(ExternalReferenceRecord {
                id: external_id(definition_uuid),
                definition_uuid: format!("{definition_uuid}"),
                full_path: value.full_path.clone(),
                relative_path: value.relative_path.clone(),
                relative_path_preferred: false,
                byte_count: Some(value.content_hash.byte_count),
                hash_time: Some(value.content_hash.hash_time),
                content_time: Some(value.content_hash.content_time),
                name_sha1: Some(lower_hex(&value.content_hash.name_sha1)),
                content_sha1: Some(lower_hex(&value.content_hash.content_sha1)),
                path_status: Some(value.path_status),
                embedded_file_uuid: value.embedded_file_id.map(|id| format!("{id}")),
                links,
            })
        }
        LinkSource::LegacyFull(path) => (path.as_str(), "", false),
        LinkSource::LegacyRelative {
            full_path,
            relative_path,
        } => (
            full_path.as_ref().map_or("", |path| path.as_str()),
            relative_path.as_str(),
            true,
        ),
    };
    Some(ExternalReferenceRecord {
        id: external_id(definition_uuid),
        definition_uuid: format!("{definition_uuid}"),
        full_path: full_path.to_owned(),
        relative_path: relative_path.to_owned(),
        relative_path_preferred,
        byte_count: None,
        hash_time: None,
        content_time: None,
        name_sha1: None,
        content_sha1: None,
        path_status: None,
        embedded_file_uuid: None,
        links,
    })
}

/// Installs the source product graph without requiring occurrence expansion,
/// and returns the given-up occurrence objects.
pub(crate) fn install(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    scan: &Scan<'_>,
    ir: &mut CadIr,
) -> Result<Vec<GivenUpPart>, CodecError> {
    let mut given_up = Vec::new();
    let mut object_records = HashMap::<Uuid, Vec<(usize, String)>>::new();
    for (source_order, object) in scan.objects.iter().enumerate() {
        if let Some(identity) = object.identity() {
            let rows = object_records.entry(identity.object_id).or_default();

            rows.push((
                source_order,
                format!("rhino:object:record#{source_order:06}"),
            ));
        }
    }

    let mut definitions = Vec::new();
    let mut external = Vec::new();
    for definition in scan.definitions.definitions() {
        let external_reference = external_record(definition.id(), &definition.link);
        let external_id = external_reference.as_ref().map(|value| value.id.clone());
        if let Some(value) = external_reference {
            external.push(value);
        }
        let mut links = Vec::new();
        for matches in definition
            .members
            .iter()
            .filter_map(|id| object_records.get(id))
            .filter(|matches| matches.len() == 1)
        {
            links.push(matches[0].1.clone());
        }
        if let Some(id) = &external_id {
            links.push(id.to_owned());
        }
        links.sort();
        links.dedup();
        let mut member_object_ids = Vec::new();
        for id in &definition.members {
            member_object_ids.push(format!("{id}"));
        }

        definitions.push(DefinitionRecord {
            id: definition_id(definition.id()),
            source_offset: cadmpeg_core::decode::u64_from_index(definition.source_range.start),
            source_uuid: format!("{}", definition.id()),
            archive_index: definition.index,
            name: definition.name.clone(),
            description: definition.description.clone(),
            url: definition.url.clone(),
            url_tag: definition.url_tag.clone(),
            kind: definition.kind,
            member_object_ids,
            units: &definition.units,
            linked_depth: definition.linked_depth,
            linked_component_appearance: definition.linked_appearance,
            external_reference: external_id,
            links,
        });
    }

    let binding = UnitBinding::from_units(scan.metadata.settings.units.as_ref());
    let mut member_definitions = HashMap::<Uuid, Vec<String>>::new();
    let mut definition_ids = HashSet::new();
    for definition in scan.definitions.definitions() {
        definition_ids.insert(definition.id());
        for member in &definition.members {
            let parents = member_definitions.entry(*member).or_default();

            parents.push(format!("{}", definition.id()));
        }
    }
    for parents in member_definitions.values_mut() {
        parents.sort();
        parents.dedup();
    }
    let mut occurrences = Vec::new();
    for (source_order, object) in scan.objects.iter().enumerate() {
        let Some(object) = object.framed() else {
            continue;
        };
        if !crate::instances::is_reference_class(object.class_uuid) {
            continue;
        }
        let identity = &object.identity;
        let reference = match crate::instances::parse_reference(
            scan.data,
            object.class_data_range.clone(),
        ) {
            Ok(reference) => reference,
            Err(error) => {
                given_up.push(crate::container::give_up_object_record(
                    ctx,
                    scan.data,
                    source_order,
                    object.range.clone(),
                    error.cause(),
                    format_args!(
                        "product occurrence {} at offset {} (class {}) could not be transferred: {error}",
                        identity.source_id, object.range.start, object.class_uuid
                    ),
                )?);
                continue;
            }
        };
        let transform = OccurrenceTransform::from_source(reference.transform(), binding);
        let definition = definition_id(reference.definition_id());
        let object_record = format!("rhino:object:record#{source_order:06}");
        let mut parents = Vec::new();
        if let Some(source_parents) = member_definitions.get(&identity.object_id) {
            for parent in source_parents {
                parents.push(parent.to_owned());
            }
        }
        let key = if identity.object_id.is_nil()
            || object_records
                .get(&identity.object_id)
                .is_some_and(|matches| matches.len() != 1)
        {
            format!("record-{source_order:06}")
        } else {
            format!("{}", identity.object_id)
        };
        let mut links = Vec::new();
        links.push(object_record);
        if definition_ids.contains(&reference.definition_id()) {
            links.push(definition);
        }
        links.sort();

        occurrences.push(OccurrenceRecord {
            id: format!("rhino:product:occurrence#{key}"),
            source_offset: cadmpeg_core::decode::u64_from_index(object.range.start),
            source_uuid: format!("{}", identity.object_id),
            definition_uuid: format!("{}", reference.definition_id()),
            transform,
            parent_definition_uuids: parents,
            name: identity.name.clone(),
            visible: identity.effective_visible,
            links,
        });
    }

    let namespace = ir.native.own_mut(token);
    namespace.set_arena(ctx, "product_definitions", &definitions)?;
    namespace.set_arena(ctx, "product_occurrences", &occurrences)?;
    namespace.set_arena(ctx, "external_references", &external)?;
    Ok(given_up)
}

#[cfg(test)]
mod tests {
    use super::install;
    use crate::test_support::test_dump::{
        object_record_with_payload, scan_with_objects, INSTANCE_REFERENCE_CLASS,
    };
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_test_support::{wire, EditableDecodeResult};

    #[test]
    fn malformed_reference_is_reported_with_its_source_record() {
        let scan = scan_with_objects(&[object_record_with_payload(
            crate::chunks::ArchiveVersion::V5,
            0x1000,
            INSTANCE_REFERENCE_CLASS,
            &[],
        )]);
        let source_offset = scan.objects[0].range().start;
        let source_id = scan.objects[0]
            .identity()
            .expect("test object identity")
            .source_id
            .clone();
        let mut ir = CadIr::empty();
        let given_up = install(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            &mut ir,
        )
        .expect("other product records remain transferable");
        let [part] = given_up.as_slice() else {
            panic!("one given-up occurrence: {given_up:?}");
        };
        let loss = part.loss();
        assert_eq!(
            loss.code,
            cadmpeg_ir::unknown::part::record_unreadable_kind()
        );
        assert!(loss.message.starts_with(&format!(
            "part object-record stream=\"\" offset={source_offset} length={} record={}: ",
            scan.objects[0].range().len(),
            part.id()
        )));
        assert!(loss.message.contains(&source_id));
        assert!(loss.message.contains(&format!("at offset {source_offset}")));
        assert!(loss.message.contains("could not be transferred"));
        assert!(
            ir.native.namespace_any("rhino").unwrap().arenas()["product_occurrences"].is_empty()
        );
    }

    #[test]
    fn complete_occurrences_keep_transform_units_and_finite_source_values_together() {
        use crate::test_support::test_dump as support;
        use cadmpeg_ir::codec::{Codec, DecodeOptions};

        let archive = crate::chunks::ArchiveVersion::V8;
        for (unit, translation, expected_translation, expected_units) in [
            (Some(2), [3.0, -4.0, 5.0], [3.0, -4.0, 5.0], "millimeter"),
            (Some(3), [3.0, -4.0, 5.0], [30.0, -40.0, 50.0], "millimeter"),
            (
                Some(0),
                [3.0, -4.0, 5.0],
                [3.0, -4.0, 5.0],
                "source_length_unit",
            ),
            (
                Some(255),
                [3.0, -4.0, 5.0],
                [3.0, -4.0, 5.0],
                "source_length_unit",
            ),
            (
                None,
                [3.0, -4.0, 5.0],
                [3.0, -4.0, 5.0],
                "source_length_unit",
            ),
            (
                Some(3),
                [f64::MAX, -4.0, 5.0],
                [f64::MAX, -4.0, 5.0],
                "source_length_unit",
            ),
        ] {
            let source = [
                [2.0, 1.0, 0.0, translation[0]],
                [0.0, 1.0, 0.0, translation[1]],
                [0.0, 0.0, 1.0, translation[2]],
                [0.0, 0.0, 0.0, 1.0],
            ];
            let record = support::object_record_with_payload(
                archive,
                0x1000,
                INSTANCE_REFERENCE_CLASS,
                &support::instance_reference_payload([0x51; 16], source),
            );
            let settings = unit
                .map(|unit| vec![support::units_record(archive, unit)])
                .unwrap_or_default();
            let bytes = support::minimal_document(
                "80",
                &[
                    support::table(archive, 0x1000_0014, &[]),
                    support::table(archive, 0x1000_0015, &settings),
                    support::table(archive, 0x1000_0013, std::slice::from_ref(&record)),
                ],
            );
            let decoded = EditableDecodeResult::from(
                crate::RhinoCodec
                    .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
                    .expect("complete occurrence decode"),
            );
            let ir: CadIr = json::from_slice(
                &json::to_vec(decoded.ir()).expect("occurrence CADIR serialization"),
            )
            .expect("occurrence CADIR admission");
            let namespace = ir
                .native
                .namespace_any("rhino")
                .expect("Rhino native namespace");
            let occurrences = &namespace.arenas()["product_occurrences"];
            assert_eq!(occurrences.len(), 1, "unit={unit:?}");
            let occurrence = json::to_value(&occurrences[0]).expect("occurrence JSON");
            assert_eq!(occurrence["transform_units"], expected_units);
            assert_eq!(
                occurrence["transform"],
                cadmpeg_core::json!([
                    [2.0, 1.0, 0.0, expected_translation[0]],
                    [0.0, 1.0, 0.0, expected_translation[1]],
                    [0.0, 0.0, 1.0, expected_translation[2]],
                    [0.0, 0.0, 0.0, 1.0],
                ])
            );
            assert_eq!(
                occurrence["links"],
                cadmpeg_core::json!(["rhino:object:record#000000"])
            );
            assert_eq!(
                decoded
                    .source_fidelity()
                    .retained_record("rhino:object:record#000000")
                    .expect("retained occurrence source")
                    .data(),
                Some(record.as_slice())
            );
            // An unresolved definition is legal in the retained native graph.
            assert!(ir.geometry.bodies.is_empty());
        }
    }

    #[test]
    fn complete_product_recovers_after_malformed_occurrences_with_located_losses() {
        use crate::test_support::test_dump as support;
        use cadmpeg_ir::codec::{Codec, DecodeOptions};

        let archive = crate::chunks::ArchiveVersion::V8;
        let definition = [0x51; 16];
        let valid = cadmpeg_ir::transform::Transform::identity().rows();
        let mut singular = valid;
        singular[2][2] = 0.0;
        let mut nonfinite = valid;
        nonfinite[0][0] = f64::NAN;
        let objects = [
            support::object_record_with_payload(archive, 0x1000, INSTANCE_REFERENCE_CLASS, &[]),
            support::object_record_with_payload(
                archive,
                0x1000,
                INSTANCE_REFERENCE_CLASS,
                &support::instance_reference_payload(definition, singular),
            ),
            support::object_record_with_payload(
                archive,
                0x1000,
                INSTANCE_REFERENCE_CLASS,
                &support::instance_reference_payload(definition, nonfinite),
            ),
            support::object_record_with_payload(
                archive,
                0x1000,
                INSTANCE_REFERENCE_CLASS,
                &support::instance_reference_payload(definition, valid),
            ),
            support::object_record_with_payload(
                archive,
                1,
                support::POINT_CLASS,
                &support::point_payload([1.0, 2.0, 3.0]),
            ),
        ];
        let bytes = support::minimal_document(
            "80",
            &[
                support::table(archive, 0x1000_0014, &[]),
                support::table(archive, 0x1000_0015, &[support::units_record(archive, 2)]),
                support::table(archive, 0x1000_0013, &objects),
            ],
        );
        let scan = crate::container::scan_owned(bytes.clone()).expect("complete product framing");
        let bytes_for_pinned = bytes.clone();
        let decoded = EditableDecodeResult::from(
            crate::RhinoCodec
                .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
                .expect("later valid records recover"),
        );
        let ir: CadIr =
            json::from_slice(&json::to_vec(decoded.ir()).expect("product CADIR serialization"))
                .expect("product CADIR admission");
        assert_eq!(ir.geometry.points.len(), 1);
        let records = &ir.native.namespace_any("rhino").unwrap().arenas()["product_occurrences"];
        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0].field("source_offset"),
            Some(cadmpeg_core::json!(scan.objects[3].range().start))
        );
        for (index, object) in objects.iter().take(3).enumerate() {
            let source = scan.objects[index]
                .framed()
                .expect("framed malformed occurrence");
            let record = format!("rhino:object:record#{index:06}");
            let loss = crate::container::tests::assert_part_given_up(
                decoded.ir(),
                decoded.source_fidelity(),
                &decoded.report().losses,
                ("object-record", source.range.start),
                Some(&record),
                &record,
                // The empty payload breaks the reference grammar; a singular or
                // non-finite transform has no typed reading.
                if index == 0 {
                    cadmpeg_ir::unknown::part::Cause::Unreadable
                } else {
                    cadmpeg_ir::unknown::part::Cause::Undecoded
                },
            );
            let provenance = loss.provenance.as_ref().expect("located product loss");
            assert_eq!(wire::field::<String>(&provenance, "format"), "rhino");
            assert_eq!(
                provenance.offset,
                cadmpeg_core::decode::u64_from_index(source.range.start)
            );
            assert!(loss.message.contains(&source.identity.source_id));
            assert!(loss
                .message
                .contains(&format!("(class {})", source.class_uuid)));
            assert_eq!(
                decoded
                    .source_fidelity()
                    .retained_record(&record)
                    .expect("complete malformed source retained")
                    .data(),
                Some(object.as_slice())
            );
        }
        let mut pinned = DecodeOptions::default();
        pinned.strictness.pinned = true;
        let failure = crate::RhinoCodec
            .decode(&mut std::io::Cursor::new(bytes_for_pinned), &pinned)
            .expect_err("a pinned decode refuses an unreadable product occurrence");
        let cadmpeg_ir::codec::DecodeFailure::StrictRejected { rejection } = &failure else {
            panic!("expected a strict rejection, got {failure:?}");
        };
        assert_eq!(
            rejection.loss().code,
            cadmpeg_ir::unknown::part::record_unreadable_kind()
        );
    }
}
