// SPDX-License-Identifier: Apache-2.0
//! The `f3d:` URN identifier scheme.
//!
//! Segment vocabulary, separators, ordering, escaping, and `#{len}:{key}`
//! length-prefixes. Callers build IDs through the named functions below.

pub(crate) const SCHEME_PREFIX: &str = "f3d:";

pub(crate) const ID_FORMAT: cadmpeg_asm::ids::IdFormat = cadmpeg_asm::asm_format!("f3d");

pub(crate) const DEFAULT_STREAM: &str = "f3d:design";

pub(crate) fn native_stream(id: &str) -> Option<&str> {
    id.rsplit_once(':').map(|(stream, _)| stream)
}

pub(crate) fn member_key(id: &str) -> Option<&str> {
    id.starts_with(SCHEME_PREFIX)
        .then(|| cadmpeg_ir::ids::component::key(id))
        .flatten()
}

/// Whether `id` is an identity of the root file.
pub(crate) fn is_root_identity(id: &str) -> bool {
    id.starts_with(SCHEME_PREFIX) && member_key(id).is_none()
}

pub(crate) fn record_stream(id: &str) -> Option<&str> {
    let (scope, _) = id.strip_prefix(SCHEME_PREFIX)?.split_once(':')?;
    id.get(..SCHEME_PREFIX.len() + scope.len())
}

pub(crate) fn qualify(id: &str, key: &str) -> Option<String> {
    id.starts_with(SCHEME_PREFIX)
        .then(|| cadmpeg_ir::ids::component::qualify(id, key))
        .flatten()
}

pub(crate) fn derived(
    source: &str,
    namespace: cadmpeg_ir::ids::IdentityNamespace,
) -> (
    cadmpeg_ir::ids::IdentityNamespace,
    std::borrow::Cow<'_, str>,
) {
    let (key, alone) = cadmpeg_ir::ids::component::split(source);
    let namespace = key
        .and_then(|key| cadmpeg_ir::ids::component::qualify_namespace(&namespace, key).ok())
        .unwrap_or(namespace);
    (namespace, alone)
}

pub(crate) fn member_definition_id(
    placing: Option<&str>,
    key: &str,
) -> Result<cadmpeg_ir::ids::ProductDefinitionId, cadmpeg_ir::ids::IdentityError> {
    let id = format!("{SCHEME_PREFIX}{MEMBER_DEFINITION_SCOPE}{key}");
    cadmpeg_ir::ids::ProductDefinitionId::mint(
        placing
            .and_then(|placing| qualify(&id, placing))
            .unwrap_or(id),
    )
}

pub(crate) const MEMBER_DEFINITION_SCOPE: &str = "xref:product-definition#";

pub(crate) fn member_definition_key(id: &str) -> Option<&str> {
    let local = id.strip_prefix(SCHEME_PREFIX)?;
    let local = local.split_once('@').map_or(local, |(_, local)| local);
    local.strip_prefix(MEMBER_DEFINITION_SCOPE)
}

pub(crate) fn is_member_identity(id: &str) -> bool {
    member_key(id).is_some() || member_definition_key(id).is_some()
}

pub(crate) fn same_native_occurrence(left: &str, right: &str) -> bool {
    member_key(left) == member_key(right)
}

pub(crate) fn design_segment(id: &str) -> Option<&str> {
    let stream = native_stream(id)?;
    let (segment, entry) = stream.rsplit_once('/')?;
    matches!(entry, "MetaStream.dat" | "BulkStream.dat").then_some(segment)
}

pub(crate) const FILE_SOURCE_IMAGE_ID: &str = "f3d:file:source-image#0";

pub(crate) const DESIGN_INTENT_FAILURE_ID: &str = "f3d:design:intent-failure#0";

pub(crate) fn file_source_image_id() -> cadmpeg_ir::ids::UnknownId {
    cadmpeg_ir::ids::UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "file", "source-image"),
        cadmpeg_ir::identity_key!("0"),
    )
}

pub(crate) const ARCHIVE_PRODUCT_DEFINITION_ID: &str = "f3d:archive:product-definition#0";

pub(crate) fn archive_product_definition_id() -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "archive", "product-definition"),
        cadmpeg_ir::identity_key!("0"),
    )
}

pub(crate) fn brep_face_id(
    index: impl Into<cadmpeg_ir::ids::IdentityKey>,
) -> cadmpeg_ir::ids::FaceId {
    cadmpeg_ir::ids::FaceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "brep", "entity"),
        index,
    )
}

pub(crate) fn appearance_id(key: cadmpeg_ir::ids::IdentityKey) -> cadmpeg_ir::ids::AppearanceId {
    cadmpeg_ir::ids::AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "design", "appearance"),
        key,
    )
}

pub(crate) fn physical_material_id(
    key: cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::PhysicalMaterialId {
    cadmpeg_ir::ids::PhysicalMaterialId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "design", "physical-material"),
        key,
    )
}

pub(crate) fn body_mass_properties_id(
    body: &cadmpeg_ir::ids::BodyId,
) -> cadmpeg_ir::ids::MassPropertiesId {
    let body_key = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(body.as_str());
    let key = cadmpeg_ir::identity_key!("body")
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&body_key);
    cadmpeg_ir::ids::MassPropertiesId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "physics", "mass-properties"),
        key,
    )
}

pub(crate) fn body_appearance_binding_id(
    entity_suffix: u64,
    visual_guid: cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::AppearanceBindingId {
    let key = cadmpeg_ir::ids::IdentityKey::from(entity_suffix).colon(visual_guid);
    cadmpeg_ir::ids::AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "appearance", "body"),
        key,
    )
}

pub(crate) fn assignment_appearance_binding_id(
    entity_id: &str,
    visual_guid: cadmpeg_ir::ids::IdentityKey,
) -> Result<cadmpeg_ir::ids::AppearanceBindingId, cadmpeg_ir::ids::IdentityError> {
    let entity = cadmpeg_ir::ids::IdentityKeyTail::try_new(entity_id)?;
    let key = cadmpeg_ir::identity_key!(":")
        .with_prefix(&entity)
        .then(visual_guid);
    Ok(cadmpeg_ir::ids::AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "appearance", "binding"),
        key,
    ))
}

pub(crate) fn occurrence_appearance_binding_id(
    stream: &str,
    entity: u64,
    body: &cadmpeg_ir::ids::BodyId,
    path: &[&cadmpeg_ir::ids::OccurrenceId],
) -> cadmpeg_ir::ids::AppearanceBindingId {
    let mut key = cadmpeg_ir::ids::IdentityKey::from(entity);
    let members = std::iter::once(stream)
        .chain(std::iter::once(body.as_str()))
        .chain(path.iter().map(|occurrence| occurrence.as_str()));
    for member in members {
        let member = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(member);
        key = key.then(cadmpeg_ir::identity_key!(":")).with_tail(&member);
    }
    cadmpeg_ir::ids::AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "appearance", "occurrence"),
        key,
    )
}

pub(crate) fn face_appearance_binding_id(
    face_guid: &str,
    visual_guid: cadmpeg_ir::ids::IdentityKey,
    face: &cadmpeg_ir::ids::FaceId,
) -> Result<cadmpeg_ir::ids::AppearanceBindingId, cadmpeg_ir::ids::IdentityError> {
    let face_guid = cadmpeg_ir::ids::IdentityKeyTail::try_new(face_guid)?;
    let key = cadmpeg_ir::identity_key!(":")
        .with_prefix(&face_guid)
        .then(visual_guid)
        .colon(length_prefixed(face.as_str()));
    Ok(cadmpeg_ir::ids::AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "appearance", "face"),
        key,
    ))
}

pub(crate) fn document_prefix(stream: &str) -> &str {
    let local = stream.strip_prefix("f3d:").unwrap_or(stream);
    let scope = local.split_once(':').map_or(local, |(scope, _)| scope);
    scope
        .split_once('@')
        .map_or("", |(key, _)| &local[..=key.len()])
}

/// The identity prefix of the records of the document whose stored
/// histories the scope of `definition` reads: the archive member's own
/// prefix where `definition` is that member's `File` definition, which is a
/// record of the document that places the member, and else the document of
/// `definition`.
pub(crate) fn history_prefix(definition: &str) -> String {
    match member_definition_key(definition) {
        Some(key) => format!("{key}@"),
        None => document_prefix(definition).to_owned(),
    }
}

/// The folder of the flat-pattern asset, which stores a Design segment of its
/// own beside the Design asset.
pub(crate) const FLAT_PATTERN_FOLDER: &str = "FlatPatternAssetSubType/";

/// Whether the native stream `stream` lies in the flat-pattern asset of its
/// document.
pub(crate) fn is_flat_pattern_stream(stream: &str) -> bool {
    let local = stream.strip_prefix("f3d:").unwrap_or(stream);
    local
        .strip_prefix(document_prefix(stream))
        .is_some_and(|scope| scope.starts_with(FLAT_PATTERN_FOLDER))
}

/// Build a T-spline identity from its source entry key.
#[cfg(test)]
pub(crate) fn subd_id(
    source_key: &str,
) -> Result<cadmpeg_ir::ids::SubdId, cadmpeg_ir::ids::IdentityError> {
    let key = cadmpeg_ir::ids::IdentityKey::try_new(source_key)?;
    Ok(cadmpeg_ir::ids::SubdId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "tspline", "subd"),
        key,
    ))
}

pub(crate) fn identity_key_component(value: &str) -> String {
    cadmpeg_ir::ids::IdentityKeyTail::percent_encode(value)
        .as_str()
        .to_owned()
}

pub(crate) fn decode_identity_key_component(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::new();
    (|| {
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at] != b'%' {
                decoded.push(bytes[at]);
                at += 1;
                continue;
            }
            let pair = bytes.get(at + 1..at + 3)?;
            let digit = |byte: u8| match byte {
                b'0'..=b'9' => Some(byte - b'0'),
                b'a'..=b'f' => Some(byte - b'a' + 10),
                b'A'..=b'F' => Some(byte - b'A' + 10),
                _ => None,
            };
            decoded.push(digit(pair[0])? * 16 + digit(pair[1])?);
            at += 3;
        }
        String::from_utf8(decoded).ok()
    })()
}

pub(crate) fn brep_entity_id(index: impl std::fmt::Display) -> String {
    format!("f3d:brep:entity#{index}")
}

pub(crate) fn occurrence_id(key: cadmpeg_ir::ids::IdentityKey) -> cadmpeg_ir::ids::OccurrenceId {
    cadmpeg_ir::ids::OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "occurrence"),
        key,
    )
}

pub(crate) fn stream_scoped_key(
    stream: &str,
    key: cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::IdentityKey {
    cadmpeg_ir::identity_key!("stream")
        .with_hex_bytes(stream.as_bytes())
        .colon(key)
}

pub(crate) fn length_prefixed(value: &str) -> cadmpeg_ir::ids::IdentityKey {
    let value = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(value);
    cadmpeg_ir::ids::IdentityKey::from(value.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&value)
}

pub(crate) fn neutral_xref_occurrence_id(
    reference_ordinal: u32,
    occurrence_ordinal: u32,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(
        cadmpeg_ir::identity_key!("xref")
            .dash(reference_ordinal)
            .dash(occurrence_ordinal),
    )
}

pub(crate) fn nested_xref_occurrence_id(
    parent: &cadmpeg_ir::ids::OccurrenceId,
    reference_ordinal: u32,
    occurrence_ordinal: u32,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(
        cadmpeg_ir::ids::Identity::from(parent.clone()).key().colon(
            cadmpeg_ir::identity_key!("xref")
                .dash(reference_ordinal)
                .dash(occurrence_ordinal),
        ),
    )
}

pub(crate) fn neutral_component_record_id(
    stream: &str,
    record_index: u64,
) -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "component"),
        stream_scoped_key(stream, cadmpeg_ir::ids::IdentityKey::from(record_index)),
    )
}

pub(crate) const STORED_FRAME_GROUP_SUFFIX: &str = ":product-definition#stored-frame";

pub(crate) fn is_stored_frame_group(id: &cadmpeg_ir::ids::ProductDefinitionId) -> bool {
    [STORED_FRAME_GROUP_SUFFIX, "/stored-frame"]
        .iter()
        .any(|suffix| id.as_str().ends_with(suffix))
}

pub(crate) fn nested_occurrence_id(
    parent: &cadmpeg_ir::ids::OccurrenceId,
    own: &cadmpeg_ir::ids::OccurrenceId,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(
        cadmpeg_ir::ids::Identity::from(parent.clone())
            .key()
            .colon(cadmpeg_ir::ids::Identity::from(own.clone()).key()),
    )
}

pub(crate) fn assembly_group_member(
    group: &cadmpeg_ir::products::JointId,
    member: &cadmpeg_ir::products::JointId,
) -> Option<usize> {
    member
        .as_str()
        .strip_prefix(group.as_str())?
        .strip_prefix('m')?
        .parse()
        .ok()
}

pub(crate) fn feature_input_topology_id(
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    previous_state_id: i64,
) -> cadmpeg_ir::ids::FeatureInputTopologyId {
    history_input_state_id(&feature_input_prefix(feature_id, previous_state_id))
}

pub(crate) fn configuration_entry_id(
    entry_name: &str,
    scope: &cadmpeg_ir::ids::IdentityComponent,
) -> String {
    format!(
        "f3d:{}:entry#{}",
        scope.as_str(),
        identity_key_component(entry_name)
    )
}

pub(crate) fn neutral_configuration_id(
    entry_name: &str,
    row_id: &str,
) -> cadmpeg_ir::design::ids::ConfigurationId {
    configuration_id(
        &cadmpeg_ir::identity_namespace!("f3d", "configuration", "variant"),
        entry_name,
        row_id,
    )
}

pub(crate) fn configuration_id(
    namespace: &cadmpeg_ir::ids::IdentityNamespace,
    entry_name: &str,
    row_id: &str,
) -> cadmpeg_ir::design::ids::ConfigurationId {
    let key = length_prefixed(entry_name).then(length_prefixed(row_id));
    cadmpeg_ir::design::ids::ConfigurationId::compose(namespace, key)
}

pub(crate) fn neutral_sheet_metal_rule_id(
    definition: &cadmpeg_ir::ids::ProductDefinitionId,
    stream: &str,
    record_index: u64,
) -> cadmpeg_ir::design::ids::SheetMetalRuleId {
    let key = length_prefixed(definition.as_str())
        .then(length_prefixed(stream))
        .colon(record_index);
    cadmpeg_ir::design::ids::SheetMetalRuleId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "sheet-metal-rule"),
        key,
    ))
}

pub(crate) fn neutral_feature_id_parts(
    stream: &str,
    kind: &str,
    feature_ordinal: u32,
    scope_record_index: u32,
) -> cadmpeg_ir::design::ids::FeatureId {
    let (namespace, stream) = derived(
        stream,
        cadmpeg_ir::identity_namespace!("f3d", "model", "feature"),
    );
    let key = length_prefixed(&stream)
        .then(length_prefixed(kind))
        .then(feature_ordinal)
        .colon(scope_record_index);
    cadmpeg_ir::design::ids::FeatureId::compose(&namespace, key)
}

pub(crate) fn neutral_asset_id(entry_name: &str) -> cadmpeg_ir::assets::AssetId {
    cadmpeg_ir::assets::AssetId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "asset"),
        length_prefixed(entry_name),
    )
}

pub(crate) fn neutral_parameter_id_of(
    record_id: &str,
    record_index: u32,
) -> cadmpeg_ir::design::ids::ParameterId {
    neutral_parameter_id_parts(
        native_stream(record_id).unwrap_or(DEFAULT_STREAM),
        record_index,
    )
}

pub(crate) fn neutral_parameter_id_parts(
    stream: &str,
    record_index: u32,
) -> cadmpeg_ir::design::ids::ParameterId {
    let (namespace, stream) = derived(
        stream,
        cadmpeg_ir::identity_namespace!("f3d", "model", "parameter"),
    );
    let key = length_prefixed(&stream).then(record_index);
    cadmpeg_ir::design::ids::ParameterId::compose(&namespace, key)
}

fn planar_entity_id(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    key: impl FnOnce(&str) -> cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::design::ids::SketchEntityId {
    let (namespace, sketch) = derived(
        sketch.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch-entity"),
    );
    cadmpeg_ir::design::ids::SketchEntityId::compose(&namespace, key(&sketch))
}

fn spatial_entity_id(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    key: impl FnOnce(&str) -> cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::design::ids::SpatialSketchEntityId {
    let (namespace, sketch) = derived(
        sketch.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "spatial-sketch-entity"),
    );
    cadmpeg_ir::design::ids::SpatialSketchEntityId::compose(&namespace, key(&sketch))
}

pub(crate) fn neutral_sketch_point_id(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    persistent_id: u64,
) -> cadmpeg_ir::design::ids::SketchEntityId {
    planar_entity_id(sketch, |sketch| {
        sketch_entity_tagged(sketch, cadmpeg_ir::identity_key!("p"), persistent_id)
    })
}

pub(crate) fn neutral_sketch_curve_id(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    primary_id: u64,
    secondary_id: u64,
) -> cadmpeg_ir::design::ids::SketchEntityId {
    planar_entity_id(sketch, |sketch| {
        sketch_entity_curve(sketch, primary_id, secondary_id)
    })
}

pub(crate) fn neutral_sketch_text_id(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    persistent_id: u64,
) -> cadmpeg_ir::design::ids::SketchEntityId {
    planar_entity_id(sketch, |sketch| {
        sketch_entity_tagged(sketch, cadmpeg_ir::identity_key!("t"), persistent_id)
    })
}

pub(crate) fn neutral_sketch_record_id(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    record_index: u32,
) -> cadmpeg_ir::design::ids::SketchEntityId {
    planar_entity_id(sketch, |sketch| {
        sketch_entity_tagged(
            sketch,
            cadmpeg_ir::identity_key!("x"),
            u64::from(record_index),
        )
    })
}

pub(crate) fn neutral_spatial_sketch_curve_id(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    primary_id: u64,
    secondary_id: u64,
) -> cadmpeg_ir::design::ids::SpatialSketchEntityId {
    spatial_entity_id(sketch, |sketch| {
        sketch_entity_curve(sketch, primary_id, secondary_id)
    })
}

pub(crate) fn neutral_spatial_sketch_point_id(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    persistent_id: u64,
) -> cadmpeg_ir::design::ids::SpatialSketchEntityId {
    spatial_entity_id(sketch, |sketch| {
        sketch_entity_tagged(sketch, cadmpeg_ir::identity_key!("p"), persistent_id)
    })
}

pub(crate) fn neutral_spatial_sketch_record_id(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    record_index: u32,
) -> cadmpeg_ir::design::ids::SpatialSketchEntityId {
    spatial_entity_id(sketch, |sketch| {
        sketch_entity_tagged(
            sketch,
            cadmpeg_ir::identity_key!("x"),
            u64::from(record_index),
        )
    })
}

pub(crate) fn neutral_spatial_sketch_surface_id(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    persistent_id: u64,
) -> cadmpeg_ir::design::ids::SpatialSketchEntityId {
    spatial_entity_id(sketch, |sketch| {
        sketch_entity_tagged(sketch, cadmpeg_ir::identity_key!("s"), persistent_id)
    })
}

fn sketch_entity_tagged(
    sketch_key: &str,
    tag: cadmpeg_ir::ids::IdentityKey,
    id: u64,
) -> cadmpeg_ir::ids::IdentityKey {
    length_prefixed(sketch_key).then(tag).then(id)
}

fn sketch_entity_curve(
    sketch_key: &str,
    primary_id: u64,
    secondary_id: u64,
) -> cadmpeg_ir::ids::IdentityKey {
    length_prefixed(sketch_key)
        .then(cadmpeg_ir::identity_key!("c"))
        .then(primary_id)
        .colon(secondary_id)
}

pub(crate) fn neutral_sketch_constraint_id(
    native_ref: &str,
    record_index: u32,
) -> cadmpeg_ir::design::ids::SketchConstraintId {
    let (namespace, stream) = derived(
        native_stream(native_ref).unwrap_or(DEFAULT_STREAM),
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch-constraint"),
    );
    let stream = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(&stream);
    cadmpeg_ir::design::ids::SketchConstraintId::compose(
        &namespace,
        cadmpeg_ir::identity_key!("@")
            .then(record_index)
            .with_prefix(&stream),
    )
}

pub(crate) fn neutral_dimension_constraint_id(
    parameter: &cadmpeg_ir::design::ids::ParameterId,
    form: &str,
) -> cadmpeg_ir::design::ids::SketchConstraintId {
    let (namespace, _) = derived(
        parameter.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch-constraint"),
    );
    let parameter_key = parameter.key();
    cadmpeg_ir::design::ids::SketchConstraintId::compose(
        &namespace,
        cadmpeg_ir::identity_key!("dimension")
            .colon(parameter_key.as_str().len())
            .colon(parameter_key)
            .then(length_prefixed(form)),
    )
}

pub(crate) fn history_input_prefix(
    feature_key: &cadmpeg_ir::ids::IdentityKey,
    previous_state_id: impl Into<cadmpeg_ir::ids::IdentityKey>,
) -> cadmpeg_ir::ids::IdentityKey {
    cadmpeg_ir::ids::IdentityKey::from(feature_key.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .then(feature_key)
        .colon(previous_state_id)
}

pub(crate) fn feature_input_prefix(
    feature: &cadmpeg_ir::design::ids::FeatureId,
    previous_state_id: i64,
) -> cadmpeg_ir::ids::IdentityKey {
    history_input_prefix(&feature.key(), previous_state_id)
}

pub(crate) fn history_input_state_id(
    prefix: &cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::FeatureInputTopologyId {
    cadmpeg_ir::ids::FeatureInputTopologyId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "history-input", "state"),
        prefix.clone(),
    )
}

pub(crate) fn history_input_face_id(
    prefix: &cadmpeg_ir::ids::IdentityKey,
    slot: impl Into<cadmpeg_ir::ids::IdentityKey>,
) -> cadmpeg_ir::ids::HistoricalFaceId {
    cadmpeg_ir::ids::HistoricalFaceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "history-input", "face"),
        prefix.clone().colon(slot),
    )
}

pub(crate) fn native_scope(name: &str) -> String {
    format!("f3d:{}", identity_key_component(name))
}

pub(crate) fn encoded_identity_key_component_matches(encoded: &str, source: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut actual = encoded.as_bytes().iter().peekable();
    for character in source.chars() {
        if character == '@' && actual.next_if_eq(&&b'@').is_some() {
            continue;
        }
        let mut buffer = [0; 4];
        let bytes = character.encode_utf8(&mut buffer).as_bytes();
        if cadmpeg_ir::ids::IdentityKeyTail::escapes(character) {
            for &byte in bytes {
                for expected in [
                    b'%',
                    HEX[usize::from(byte >> 4)],
                    HEX[usize::from(byte & 0x0f)],
                ] {
                    if actual.next() != Some(&expected) {
                        return false;
                    }
                }
            }
        } else {
            for byte in bytes {
                if actual.next() != Some(byte) {
                    return false;
                }
            }
        }
    }
    actual.next().is_none()
}

pub(crate) fn native_scope_matches(stream: &str, entry: &str) -> bool {
    fn encoded_len(source: &str) -> Option<usize> {
        source.chars().try_fold(0usize, |length, character| {
            let width = if cadmpeg_ir::ids::IdentityKeyTail::escapes(character) {
                character.len_utf8().checked_mul(3)?
            } else {
                character.len_utf8()
            };
            length.checked_add(width)
        })
    }

    let Some(encoded_length) = encoded_len(entry) else {
        return false;
    };
    stream
        .strip_prefix(SCHEME_PREFIX)
        .map(|local| local.split_once('@').map_or(local, |(_, scope)| scope))
        .is_some_and(|scope| {
            scope.len() == encoded_length && encoded_identity_key_component_matches(scope, entry)
        })
}

pub(crate) fn native_scoped_id(scope: &str, kind: &str, key: impl std::fmt::Display) -> String {
    format!("{}:{kind}#{key}", native_scope(scope))
}

/// Macro defining one `f3d:{scope}:{kind}#{offset}` native-record builder.
macro_rules! native_record_id {
    ($(#[$meta:meta])* $name:ident, $kind:literal) => {
        $(#[$meta])*
        pub(crate) fn $name(scope: &str, offset: impl std::fmt::Display) -> String {
            native_scoped_id(scope, $kind, offset)
        }
    };
}

native_record_id!(
    /// The native design-parameter record key.
    native_design_parameter_id,
    "design-parameter"
);
native_record_id!(
    /// The native design-parameter-owner record key.
    native_design_parameter_owner_id,
    "design-parameter-owner"
);
native_record_id!(
    /// The native ordered Design feature-timeline record key.
    #[cfg(test)]
    native_design_feature_timeline_id,
    "design-feature-timeline"
);
native_record_id!(
    /// The native Design component naming-space binding key.
    #[cfg(test)]
    native_design_component_naming_space_id,
    "design-component-naming-space"
);

#[cfg(test)]
pub(crate) fn native_design_feature_timeline_id_in_stream(
    stream: &str,
    offset: impl std::fmt::Display,
) -> String {
    format!("{stream}:design-feature-timeline#{offset}")
}
native_record_id!(
    /// The native design Canvas image-plane binding key.
    native_design_canvas_image_id,
    "design-canvas-image"
);
native_record_id!(
    /// The native design Decal image and target binding key.
    native_design_decal_image_id,
    "design-decal-image"
);
native_record_id!(
    /// The native persistent-reference record key.
    #[cfg(test)]
    native_persistent_reference_id,
    "persistent-reference"
);
native_record_id!(
    /// The native lost-edge-reference record key.
    #[cfg(test)]
    native_lost_edge_reference_id,
    "lost-edge-reference"
);
native_record_id!(
    /// The native design-type record key.
    #[cfg(test)]
    native_design_type_id,
    "design-type"
);
native_record_id!(
    /// The native design-record-header record key.
    #[cfg(test)]
    native_design_record_header_id,
    "design-record-header"
);
native_record_id!(
    /// The native sketch-surface record key.
    native_sketch_surface_id,
    "sketch-surface"
);
native_record_id!(
    /// The native mesh-body record key.
    #[cfg(test)]
    native_mesh_body_id,
    "mesh-body"
);
native_record_id!(
    /// The native Design mesh-feature graph key.
    #[cfg(test)]
    native_design_mesh_feature_id,
    "design-mesh-feature"
);
native_record_id!(
    /// The native design-body-member record key.
    #[cfg(test)]
    native_design_body_member_id,
    "design-body-member"
);
native_record_id!(
    /// The native design-body-binding record key.
    native_design_body_binding_id,
    "design-body-binding"
);

#[cfg(test)]
mod tests {
    use super::{
        decode_identity_key_component, design_segment, face_appearance_binding_id,
        native_design_feature_timeline_id_in_stream, native_design_type_id, native_scope,
        neutral_sketch_record_id, neutral_sketch_text_id, record_stream, same_native_occurrence,
        SCHEME_PREFIX,
    };

    #[test]
    fn a_record_stream_ends_at_the_first_colon_of_the_id() {
        let stream = native_scope("FusionAssetName[Active]/Breps.BlobParts/Body1.smbh");
        assert_eq!(
            record_stream(&format!(
                "{stream}:asm-entity-change#0000001716:000000:000001"
            )),
            Some(stream.as_str())
        );
        assert_eq!(
            record_stream(&format!("{stream}:sketch-point#30")),
            Some(stream.as_str())
        );
        assert_eq!(record_stream(&stream), None);
    }

    #[test]
    fn sheet_metal_rule_ids_preserve_owner_stream_and_record_identity() {
        let owner = cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:product-definition#root")
            .unwrap();
        let other =
            cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:product-definition#other")
                .unwrap();
        let stream = "f3d:Design #1/BulkStream.dat";
        let id = super::neutral_sheet_metal_rule_id(&owner, stream, 104);
        assert_eq!(id, super::neutral_sheet_metal_rule_id(&owner, stream, 104));
        assert_ne!(id, super::neutral_sheet_metal_rule_id(&other, stream, 104));
        assert_ne!(
            id,
            super::neutral_sheet_metal_rule_id(&owner, "f3d:Design #2/BulkStream.dat", 104)
        );
        assert_ne!(id, super::neutral_sheet_metal_rule_id(&owner, stream, 105));
        assert!(cadmpeg_ir::design::ids::SheetMetalRuleId::mint(id.as_str()).is_ok());
    }

    #[test]
    fn native_scoped_id_matches_escaped_identity_bytes() {
        let scope = "A B:#%\u{2003}é";
        let actual = super::native_scoped_id(scope, "act-guid", 42);
        assert_eq!(actual, super::native_scoped_id(scope, "act-guid", 42));
    }

    #[test]
    fn native_scope_match_preserves_direct_and_member_comparisons() {
        for entry in ["Design/BulkStream.dat", "A B:#%@\u{2003}é", ""] {
            let direct = super::native_scope(entry);
            assert!(!direct.contains('@'));
            assert!(super::native_scope_matches(&direct, entry));
            assert!(!super::native_scope_matches(&direct, "different"));
            let member = super::qualify(&direct, "part").unwrap();
            assert!(super::native_scope_matches(&member, entry));
            assert!(!super::native_scope_matches(
                &format!("{member}extra"),
                entry
            ));
        }
    }

    #[test]
    fn an_encoded_member_scope_matches_its_decoded_text() {
        let member = super::qualify(&super::native_scope("Design@1"), "pin").unwrap();
        let encoded = member.strip_prefix(super::SCHEME_PREFIX).unwrap();
        assert_eq!(encoded, "pin@Design%401");
        let decoded = super::decode_identity_key_component(encoded).unwrap();
        assert!(super::encoded_identity_key_component_matches(
            encoded, &decoded
        ));
        assert!(super::encoded_identity_key_component_matches(
            "pin%40Design",
            "pin@Design"
        ));
        assert!(!super::encoded_identity_key_component_matches(
            "pin@Design",
            "pin/Design"
        ));
    }

    #[test]
    fn member_identities_carry_the_definition_key_before_the_scope() {
        let id = super::native_scoped_id("Design/BulkStream.dat", "feature", 301);
        let member = super::qualify(&id, "pin").unwrap();
        assert_eq!(member, "f3d:pin@Design/BulkStream.dat:feature#301");
        assert_eq!(super::member_key(&member), Some("pin"));
        assert_eq!(super::member_key(&id), None);
        let nested = super::qualify(&id, "pin/xref/bolt").unwrap();
        assert_eq!(super::member_key(&nested), Some("pin/xref/bolt"));

        assert_eq!(
            super::archive_product_definition_id().as_str(),
            super::ARCHIVE_PRODUCT_DEFINITION_ID
        );
        let definition = super::member_definition_id(None, "pin").unwrap();
        assert_eq!(definition.as_str(), "f3d:xref:product-definition#pin");
        assert_eq!(
            super::member_definition_key(definition.as_str()),
            Some("pin")
        );
        assert_eq!(super::member_key(definition.as_str()), None);
        assert!(super::is_member_identity(definition.as_str()));
        let placed = super::member_definition_id(Some("pin"), "pin/xref/bolt").unwrap();
        assert_eq!(
            placed.as_str(),
            "f3d:pin@xref:product-definition#pin/xref/bolt"
        );
        assert_eq!(
            super::member_definition_key(placed.as_str()),
            Some("pin/xref/bolt")
        );
        assert!(!super::is_member_identity(&id));
    }

    #[test]
    fn raw_appearance_components_keep_legal_separators_and_reject_whitespace() {
        let id = super::assignment_appearance_binding_id(
            "part:one%20_7",
            cadmpeg_ir::identity_key!("visual"),
        )
        .unwrap();
        assert_eq!(id.as_str(), "f3d:appearance:binding#part:one%20_7:visual");
        assert!(super::assignment_appearance_binding_id(
            "part one_7",
            cadmpeg_ir::identity_key!("visual")
        )
        .is_err());
        assert_eq!(
            super::subd_id("cage:one%20").unwrap().as_str(),
            "f3d:tspline:subd#cage:one%20"
        );
    }

    #[test]
    fn design_segment_joins_sibling_meta_and_bulk_stream_ids() {
        let meta = "f3d:Asset/Design1/MetaStream.dat:design-type#10";
        let bulk = "f3d:Asset/Design1/BulkStream.dat:design-canvas-image#20";
        assert_eq!(design_segment(meta), Some("f3d:Asset/Design1"));
        assert_eq!(design_segment(meta), design_segment(bulk));
        assert_eq!(
            design_segment("f3d:Asset/Design1/Other.dat:record#20"),
            None
        );
    }

    #[test]
    fn native_ids_escape_archive_names_without_losing_the_raw_stream() {
        let entry = "Simulation Case/Design:1/MetaStream%20.dat";
        let id = native_design_type_id(entry, 10);
        assert_eq!(
            id,
            "f3d:Simulation%20Case/Design%3A1/MetaStream%2520.dat:design-type#10"
        );
        let encoded = native_scope(entry)
            .strip_prefix(SCHEME_PREFIX)
            .expect("native scheme")
            .to_owned();
        assert_eq!(
            decode_identity_key_component(&encoded).as_deref(),
            Some(entry)
        );
        assert_eq!(
            crate::writer::patch::records::native_stream(&id, ":design-type#")
                .expect("writer stream"),
            entry
        );
        assert_eq!(
            native_design_feature_timeline_id_in_stream(&native_scope(entry), 20),
            "f3d:Simulation%20Case/Design%3A1/MetaStream%2520.dat:design-feature-timeline#20"
        );
    }

    #[test]
    fn face_appearance_binding_escapes_the_nested_face_identity() {
        let id = face_appearance_binding_id(
            "face-guid",
            cadmpeg_ir::identity_key!("visual-guid"),
            &cadmpeg_ir::ids::FaceId::mint("f3d:brep/path:face#12").expect("identity grammar"),
        )
        .expect("valid test identity");
        assert_eq!(
            id.as_str(),
            "f3d:appearance:face#face-guid:visual-guid:27:f3d%3Abrep/path%3Aface%2312"
        );
        assert_eq!(id.as_str().matches('#').count(), 1);
    }

    #[test]
    fn native_occurrence_scope_isolates_members_and_includes_root_streams() {
        assert!(same_native_occurrence(
            "f3d:Asset/Design1/BulkStream.dat:record#1",
            "f3d:design:persistent-subentity-tag#1",
        ));
        assert!(same_native_occurrence(
            "f3d:root/occurrence-0@Asset/Design1/BulkStream.dat:record#1",
            "f3d:root/occurrence-0@design:persistent-subentity-tag#1",
        ));
        assert!(!same_native_occurrence(
            "f3d:root/occurrence-0@Asset/Design1/BulkStream.dat:record#1",
            "f3d:other/occurrence-0@design:persistent-subentity-tag#1",
        ));
        assert!(!same_native_occurrence(
            "f3d:root/occurrence-0/xref/child/occurrence-0@design:record#1",
            "f3d:root/occurrence-0@design:persistent-subentity-tag#1",
        ));
        assert!(!same_native_occurrence(
            "f3d:root/occurrence-0@design:record#1",
            "f3d:design:persistent-subentity-tag#1",
        ));
    }

    #[test]
    fn native_occurrence_scope_ignores_at_signs_after_the_scope() {
        assert!(same_native_occurrence(
            "f3d:model:sketch#f3d%3ADesign1/BulkStream.dat@277",
            "f3d:design:persistent-subentity-tag#1",
        ));
    }

    #[test]
    fn identityless_sketch_geometry_uses_a_disjoint_source_record_namespace() {
        let sketch = cadmpeg_ir::design::ids::SketchId::mint("f3d:model:sketch#example").unwrap();
        let persistent = neutral_sketch_text_id(&sketch, 42);
        let source_record = neutral_sketch_record_id(&sketch, 42);
        assert_ne!(persistent, source_record);
        assert_eq!(source_record, neutral_sketch_record_id(&sketch, 42));
        assert_ne!(source_record, neutral_sketch_record_id(&sketch, 43));
    }
}
