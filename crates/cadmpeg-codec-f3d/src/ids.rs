// SPDX-License-Identifier: Apache-2.0
//! The `f3d:` URN identifier scheme.
//!
//! Segment vocabulary, separators, ordering, escaping, and `#{len}:{key}`
//! length-prefixes. Callers build IDs through the named functions below.

/// The scheme prefix shared by every `f3d:` URN. Used to strip or test the
/// scheme when parsing an identity key back into its stream and tail.
pub(crate) const SCHEME_PREFIX: &str = "f3d:";

/// Format component of every entity ID this codec emits.
pub(crate) const ID_FORMAT: cadmpeg_asm::ids::IdFormat = cadmpeg_asm::asm_format!("f3d");

/// The native stream used when an identity key carries no qualifying stream —
/// the fallback for `native_stream(id).unwrap_or(..)`.
pub(crate) const DEFAULT_STREAM: &str = "f3d:design";

/// Parse the native stream segment out of an identity key: the text before the
/// final `:` separator. Returns `None` when the key carries no separator.
pub(crate) fn native_stream(id: &str) -> Option<&str> {
    id.rsplit_once(':').map(|(stream, _)| stream)
}

/// The definition key that qualifies the scope of `id` (`f3d:<key>@<scope>…`),
/// the key of the `File` definition of the archive member `id` was read from;
/// `None` for an identity of the root file.
pub(crate) fn member_key(id: &str) -> Option<&str> {
    let local = id.strip_prefix(SCHEME_PREFIX)?;
    let scope = local.split_once(':').map_or(local, |(scope, _)| scope);
    scope.split_once('@').map(|(key, _)| key)
}

/// The native stream of the record `id`, `f3d:<scope>`: the text up to the
/// first `:` after the scheme. A scope escapes `:`, and the tail after it may
/// hold more. `None` for an id with no tail.
pub(crate) fn record_stream(id: &str) -> Option<&str> {
    let (scope, _) = id.strip_prefix(SCHEME_PREFIX)?.split_once(':')?;
    id.get(..SCHEME_PREFIX.len() + scope.len())
}

/// `id` read from the archive member whose `File` definition has key `key`:
/// the key, `@`, and the scope `id` has when the member is decoded alone.
pub(crate) fn qualify(id: &str, key: &str) -> Option<String> {
    id.strip_prefix(SCHEME_PREFIX)
        .map(|local| format!("{SCHEME_PREFIX}{key}@{local}"))
}

/// The definition key of the archive member that `native` was read from, and
/// `native` as the member states it alone.
fn member_scope(native: &str) -> (Option<&str>, std::borrow::Cow<'_, str>) {
    match member_key(native) {
        Some(key) => {
            let alone = &native[SCHEME_PREFIX.len() + key.len() + 1..];
            (Some(key), format!("{SCHEME_PREFIX}{alone}").into())
        }
        None => (None, native.into()),
    }
}

/// `namespace` for a record that the record `source` states, and `source` as
/// its document states it alone. The definition key of the archive member that
/// holds `source` qualifies the namespace.
pub(crate) fn derived(
    source: &str,
    namespace: cadmpeg_ir::ids::IdentityNamespace,
) -> (
    cadmpeg_ir::ids::IdentityNamespace,
    std::borrow::Cow<'_, str>,
) {
    let (key, alone) = member_scope(source);
    let namespace = key
        .and_then(|key| {
            cadmpeg_ir::ids::IdentityNamespace::new(
                namespace.format(),
                format!("{key}@{}", namespace.scope()),
                namespace.kind(),
            )
            .ok()
        })
        .unwrap_or(namespace);
    (namespace, alone)
}

/// The `File` definition of the archive member with definition key `key`,
/// a record of the xref table of the file that places it: the root file, or
/// the member with definition key `placing`.
pub(crate) fn member_definition_id(
    placing: Option<&str>,
    key: &str,
) -> Result<cadmpeg_ir::ids::ProductDefinitionId, cadmpeg_ir::ids::IdentityError> {
    let local = format!("{MEMBER_DEFINITION_SCOPE}{key}");
    cadmpeg_ir::ids::ProductDefinitionId::mint(match placing {
        Some(placing) => format!("{SCHEME_PREFIX}{placing}@{local}"),
        None => format!("{SCHEME_PREFIX}{local}"),
    })
}

/// The scope and kind of an archive member's `File` definition, up to its
/// key.
pub(crate) const MEMBER_DEFINITION_SCOPE: &str = "xref:product-definition#";

/// The definition key of the archive member whose `File` definition `id` is.
pub(crate) fn member_definition_key(id: &str) -> Option<&str> {
    let local = id.strip_prefix(SCHEME_PREFIX)?;
    let local = local.split_once('@').map_or(local, |(_, local)| local);
    local.strip_prefix(MEMBER_DEFINITION_SCOPE)
}

/// Whether `id` is a record of an archive member, or the `File` definition
/// of one.
pub(crate) fn is_member_identity(id: &str) -> bool {
    member_key(id).is_some() || member_definition_key(id).is_some()
}

/// Return whether two native IDs belong to the same root document or archive member.
pub(crate) fn same_native_occurrence(left: &str, right: &str) -> bool {
    member_key(left) == member_key(right)
}

/// Parse the Design segment shared by sibling `MetaStream.dat` and
/// `BulkStream.dat` entries from a native record identity.
pub(crate) fn design_segment(id: &str) -> Option<&str> {
    let stream = native_stream(id)?;
    let (segment, entry) = stream.rsplit_once('/')?;
    matches!(entry, "MetaStream.dat" | "BulkStream.dat").then_some(segment)
}

/// The fixed key of the single source-image record a design carries.
pub(crate) const FILE_SOURCE_IMAGE_ID: &str = "f3d:file:source-image#0";

/// The fixed key of the single design-intent failure record a contained
/// decode carries.
pub(crate) const DESIGN_INTENT_FAILURE_ID: &str = "f3d:design:intent-failure#0";

/// The fixed identity of the retained source image record.
pub(crate) fn file_source_image_id() -> cadmpeg_ir::ids::UnknownId {
    cadmpeg_ir::ids::UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "file", "source-image"),
        cadmpeg_ir::identity_key!("0"),
    )
}

/// The identity [`archive_product_definition_id`] composes.
pub(crate) const ARCHIVE_PRODUCT_DEFINITION_ID: &str = "f3d:archive:product-definition#0";

/// The root product definition of a merged archive member.
pub(crate) fn archive_product_definition_id() -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "archive", "product-definition"),
        cadmpeg_ir::identity_key!("0"),
    )
}

/// The neutral B-rep identity for one face slot.
pub(crate) fn brep_face_id(
    index: impl Into<cadmpeg_ir::ids::IdentityKey>,
) -> cadmpeg_ir::ids::FaceId {
    cadmpeg_ir::ids::FaceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "brep", "entity"),
        index,
    )
}

/// Build an appearance identity from its source visual token.
pub(crate) fn appearance_id(key: cadmpeg_ir::ids::IdentityKey) -> cadmpeg_ir::ids::AppearanceId {
    cadmpeg_ir::ids::AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "design", "appearance"),
        key,
    )
}

/// Build a physical material identity from its `PhysMatSchema` asset GUID.
pub(crate) fn physical_material_id(
    key: cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::PhysicalMaterialId {
    cadmpeg_ir::ids::PhysicalMaterialId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "design", "physical-material"),
        key,
    )
}

/// Build a body mass-properties identity from the resolved body identity.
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

/// Build a body appearance binding identity.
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

/// Build a body assignment appearance binding identity.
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

/// Build the identity of the binding of an occurrence appearance to a body, in
/// the instance at `path` or, where that is empty, in every instance.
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

/// Build a face appearance binding identity.
pub(crate) fn face_appearance_binding_id(
    face_guid: &str,
    visual_guid: cadmpeg_ir::ids::IdentityKey,
    face: &cadmpeg_ir::ids::FaceId,
) -> Result<cadmpeg_ir::ids::AppearanceBindingId, cadmpeg_ir::ids::IdentityError> {
    let face_guid = cadmpeg_ir::ids::IdentityKeyTail::try_new(face_guid)?;
    let face_key = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(face.as_str());
    let key = cadmpeg_ir::identity_key!(":")
        .with_prefix(&face_guid)
        .then(visual_guid)
        .colon(face_key.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&face_key);
    Ok(cadmpeg_ir::ids::AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "appearance", "face"),
        key,
    ))
}

/// The identity prefix of the document that holds `stream`: the definition
/// key of the archive member and its `@`, empty for the root document.
pub(crate) fn document_prefix(stream: &str) -> &str {
    let local = stream.strip_prefix("f3d:").unwrap_or(stream);
    let scope = local.split_once(':').map_or(local, |(scope, _)| scope);
    scope
        .split_once('@')
        .map_or("", |(key, _)| &local[..=key.len()])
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

/// Percent-encode identity separators, the escape byte, and whitespace.
pub(crate) fn identity_key_component(value: &str) -> String {
    cadmpeg_ir::ids::IdentityKeyTail::percent_encode(value)
        .as_str()
        .to_owned()
}

/// Reverse [`identity_key_component`] for a complete encoded component.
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

/// The neutral B-rep topology entity key for entity `index`.
pub(crate) fn brep_entity_id(index: impl std::fmt::Display) -> String {
    format!("f3d:brep:entity#{index}")
}

/// Neutral product occurrence projected from one external-reference placement.
pub(crate) fn neutral_xref_occurrence_id(
    reference_ordinal: u32,
    occurrence_ordinal: u32,
) -> cadmpeg_ir::ids::OccurrenceId {
    cadmpeg_ir::ids::OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "occurrence"),
        cadmpeg_ir::identity_key!("xref")
            .dash(reference_ordinal)
            .dash(occurrence_ordinal),
    )
}

/// External occurrence identified by its complete containing instance path.
pub(crate) fn nested_xref_occurrence_id(
    parent: &cadmpeg_ir::ids::OccurrenceId,
    reference_ordinal: u32,
    occurrence_ordinal: u32,
) -> cadmpeg_ir::ids::OccurrenceId {
    cadmpeg_ir::ids::OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "occurrence"),
        cadmpeg_ir::ids::Identity::from(parent.clone()).key().colon(
            cadmpeg_ir::identity_key!("xref")
                .dash(reference_ordinal)
                .dash(occurrence_ordinal),
        ),
    )
}

/// Neutral local component definition projected from its record index.
pub(crate) fn neutral_component_record_id(
    stream: &str,
    record_index: u64,
) -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "component"),
        cadmpeg_ir::identity_key!("stream")
            .with_hex_bytes(stream.as_bytes())
            .colon(cadmpeg_ir::ids::IdentityKey::from(record_index)),
    )
}

/// Identity suffix of the definition that groups the fallback-owned bodies of a
/// Design stream without a component definition.
pub(crate) const STORED_FRAME_GROUP_SUFFIX: &str = ":product-definition#stored-frame";

/// Whether `id` names a group of fallback-owned bodies in their stored frame:
/// that of a Design stream or that of a component definition.
pub(crate) fn is_stored_frame_group(id: &cadmpeg_ir::ids::ProductDefinitionId) -> bool {
    [STORED_FRAME_GROUP_SUFFIX, "/stored-frame"]
        .iter()
        .any(|suffix| id.as_str().ends_with(suffix))
}

/// One instance of the nested occurrence `own`, identified by the instance
/// it sits in and its own occurrence identity.
pub(crate) fn nested_occurrence_id(
    parent: &cadmpeg_ir::ids::OccurrenceId,
    own: &cadmpeg_ir::ids::OccurrenceId,
) -> cadmpeg_ir::ids::OccurrenceId {
    cadmpeg_ir::ids::OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "occurrence"),
        cadmpeg_ir::ids::Identity::from(parent.clone())
            .key()
            .colon(cadmpeg_ir::ids::Identity::from(own.clone()).key()),
    )
}

/// The member of the rigid group whose first joint is `group` that the joint
/// `member` ties to the first member: the inverse of
/// [`crate::record_ids::neutral_assembly_group_joint_id`] under any archive
/// qualifier the two identities share.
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

/// The history-input state of `feature_id` relative to `previous_state_id`.
pub(crate) fn feature_input_topology_id(
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    previous_state_id: i64,
) -> cadmpeg_ir::ids::FeatureInputTopologyId {
    history_input_state_id(&feature_input_prefix(feature_id, previous_state_id))
}

/// The Design configuration record key for the archive entry `entry_name`.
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

/// The neutral configuration key for table row `row_id` under `entry_name`,
/// with both length-prefixed into `#{len}:{key}{len}:{key}` segments.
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

/// The id of [`neutral_configuration_id`] in `namespace`.
pub(crate) fn configuration_id(
    namespace: &cadmpeg_ir::ids::IdentityNamespace,
    entry_name: &str,
    row_id: &str,
) -> cadmpeg_ir::design::ids::ConfigurationId {
    let entry_name = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(entry_name);
    let row_id = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(row_id);
    let key = cadmpeg_ir::ids::IdentityKey::from(entry_name.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&entry_name)
        .then(row_id.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&row_id);
    cadmpeg_ir::design::ids::ConfigurationId::compose(namespace, key)
}

/// The neutral key of a rule shared by features of one document.
pub(crate) fn neutral_sheet_metal_rule_id(
    definition: &cadmpeg_ir::ids::ProductDefinitionId,
    stream: &str,
    record_index: u64,
) -> cadmpeg_ir::design::ids::SheetMetalRuleId {
    let definition = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(definition.as_str());
    let stream = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(stream);
    let key = cadmpeg_ir::ids::IdentityKey::from(definition.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&definition)
        .then(stream.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&stream)
        .colon(record_index);
    cadmpeg_ir::design::ids::SheetMetalRuleId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "sheet-metal-rule"),
        key,
    ))
}

/// The neutral feature key from its `stream`, `kind`, ordinal, and scope record
/// index, with `stream` and `kind` length-prefixed into `#{len}:{key}` segments.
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
    let stream = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(&stream);
    let kind = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(kind);
    let key = cadmpeg_ir::ids::IdentityKey::from(stream.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&stream)
        .then(kind.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&kind)
        .then(feature_ordinal)
        .colon(scope_record_index);
    cadmpeg_ir::design::ids::FeatureId::compose(&namespace, key)
}

/// The neutral embedded-asset key for one exact archive entry: the encoded
/// entry name after its encoded byte length.
pub(crate) fn neutral_asset_id(entry_name: &str) -> cadmpeg_ir::assets::AssetId {
    let entry_name = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(entry_name);
    let key = cadmpeg_ir::ids::IdentityKey::from(entry_name.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&entry_name);
    cadmpeg_ir::assets::AssetId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "asset"),
        key,
    )
}

/// The neutral parameter key of the design parameter record `record_id` at
/// `record_index`.
pub(crate) fn neutral_parameter_id_of(
    record_id: &str,
    record_index: u32,
) -> cadmpeg_ir::design::ids::ParameterId {
    neutral_parameter_id_parts(
        native_stream(record_id).unwrap_or(DEFAULT_STREAM),
        record_index,
    )
}

/// The neutral parameter key from its `stream` and indexed-record identity, with
/// `stream` length-prefixed into a `#{len}:{key}` segment.
pub(crate) fn neutral_parameter_id_parts(
    stream: &str,
    record_index: u32,
) -> cadmpeg_ir::design::ids::ParameterId {
    let (namespace, stream) = derived(
        stream,
        cadmpeg_ir::identity_namespace!("f3d", "model", "parameter"),
    );
    let stream = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(&stream);
    let key = cadmpeg_ir::ids::IdentityKey::from(stream.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&stream)
        .then(record_index);
    cadmpeg_ir::design::ids::ParameterId::compose(&namespace, key)
}

/// The neutral planar-sketch point-entity key under `sketch`.
pub(crate) fn neutral_sketch_point_id(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    persistent_id: u64,
) -> cadmpeg_ir::design::ids::SketchEntityId {
    let (namespace, sketch) = derived(
        sketch.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch-entity"),
    );
    cadmpeg_ir::design::ids::SketchEntityId::compose(
        &namespace,
        sketch_entity_tagged(&sketch, cadmpeg_ir::identity_key!("p"), persistent_id),
    )
}

/// The neutral planar-sketch curve-entity key under `sketch`.
pub(crate) fn neutral_sketch_curve_id(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    primary_id: u64,
    secondary_id: u64,
) -> cadmpeg_ir::design::ids::SketchEntityId {
    let (namespace, sketch) = derived(
        sketch.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch-entity"),
    );
    cadmpeg_ir::design::ids::SketchEntityId::compose(
        &namespace,
        sketch_entity_curve(&sketch, primary_id, secondary_id),
    )
}

/// The neutral planar-sketch text-entity key under `sketch`.
pub(crate) fn neutral_sketch_text_id(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    persistent_id: u64,
) -> cadmpeg_ir::design::ids::SketchEntityId {
    let (namespace, sketch) = derived(
        sketch.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch-entity"),
    );
    cadmpeg_ir::design::ids::SketchEntityId::compose(
        &namespace,
        sketch_entity_tagged(&sketch, cadmpeg_ir::identity_key!("t"), persistent_id),
    )
}

/// The source-local neutral key for a planar sketch record that has no
/// persistent entity identity.
pub(crate) fn neutral_sketch_record_id(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    record_index: u32,
) -> cadmpeg_ir::design::ids::SketchEntityId {
    let (namespace, sketch) = derived(
        sketch.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch-entity"),
    );
    cadmpeg_ir::design::ids::SketchEntityId::compose(
        &namespace,
        sketch_entity_tagged(
            &sketch,
            cadmpeg_ir::identity_key!("x"),
            u64::from(record_index),
        ),
    )
}

/// The neutral spatial-sketch curve-entity key under `sketch`.
pub(crate) fn neutral_spatial_sketch_curve_id(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    primary_id: u64,
    secondary_id: u64,
) -> cadmpeg_ir::design::ids::SpatialSketchEntityId {
    let (namespace, sketch) = derived(
        sketch.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "spatial-sketch-entity"),
    );
    cadmpeg_ir::design::ids::SpatialSketchEntityId::compose(
        &namespace,
        sketch_entity_curve(&sketch, primary_id, secondary_id),
    )
}

/// The neutral spatial-sketch point-entity key under `sketch`.
pub(crate) fn neutral_spatial_sketch_point_id(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    persistent_id: u64,
) -> cadmpeg_ir::design::ids::SpatialSketchEntityId {
    let (namespace, sketch) = derived(
        sketch.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "spatial-sketch-entity"),
    );
    cadmpeg_ir::design::ids::SpatialSketchEntityId::compose(
        &namespace,
        sketch_entity_tagged(&sketch, cadmpeg_ir::identity_key!("p"), persistent_id),
    )
}

/// The source-local neutral key for a spatial-sketch record that has no
/// persistent entity identity.
pub(crate) fn neutral_spatial_sketch_record_id(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    record_index: u32,
) -> cadmpeg_ir::design::ids::SpatialSketchEntityId {
    let (namespace, sketch) = derived(
        sketch.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "spatial-sketch-entity"),
    );
    cadmpeg_ir::design::ids::SpatialSketchEntityId::compose(
        &namespace,
        sketch_entity_tagged(
            &sketch,
            cadmpeg_ir::identity_key!("x"),
            u64::from(record_index),
        ),
    )
}

/// The neutral spatial-sketch surface-entity key under `sketch`.
pub(crate) fn neutral_spatial_sketch_surface_id(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    persistent_id: u64,
) -> cadmpeg_ir::design::ids::SpatialSketchEntityId {
    let (namespace, sketch) = derived(
        sketch.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "spatial-sketch-entity"),
    );
    cadmpeg_ir::design::ids::SpatialSketchEntityId::compose(
        &namespace,
        sketch_entity_tagged(&sketch, cadmpeg_ir::identity_key!("s"), persistent_id),
    )
}

/// A single-tag sketch-entity key: the escaped owning-sketch key, length-
/// prefixed, followed by a one-character tag (`p`/`t`/`s`/`x`) and one id.
fn sketch_entity_tagged(
    sketch_key: &str,
    tag: cadmpeg_ir::ids::IdentityKey,
    id: u64,
) -> cadmpeg_ir::ids::IdentityKey {
    let sketch = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(sketch_key);
    cadmpeg_ir::ids::IdentityKey::from(sketch.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&sketch)
        .then(tag)
        .then(id)
}

/// A curve sketch-entity key: the escaped owning-sketch key, length-prefixed,
/// followed by `c`, the primary id, and the colon-joined secondary id.
fn sketch_entity_curve(
    sketch_key: &str,
    primary_id: u64,
    secondary_id: u64,
) -> cadmpeg_ir::ids::IdentityKey {
    let sketch = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(sketch_key);
    cadmpeg_ir::ids::IdentityKey::from(sketch.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&sketch)
        .then(cadmpeg_ir::identity_key!("c"))
        .then(primary_id)
        .colon(secondary_id)
}

/// The neutral sketch-constraint key for `native_ref` at `record_index`.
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

/// The neutral dimension-constraint key derived from a `parameter` key and a
/// dimension `form`, with the parameter key tail and form length-prefixed.
pub(crate) fn neutral_dimension_constraint_id(
    parameter: &cadmpeg_ir::design::ids::ParameterId,
    form: &str,
) -> cadmpeg_ir::design::ids::SketchConstraintId {
    let (namespace, _) = derived(
        parameter.as_str(),
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch-constraint"),
    );
    let parameter_key = parameter.key();
    let form = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(form);
    cadmpeg_ir::design::ids::SketchConstraintId::compose(
        &namespace,
        cadmpeg_ir::identity_key!("dimension")
            .colon(parameter_key.as_str().len())
            .colon(parameter_key)
            .then(form.as_str().len())
            .then(cadmpeg_ir::identity_key!(":"))
            .with_tail(&form),
    )
}

// --- history-input topology keys -------------------------------------------
//
// A history-input key names a feature's boundary topology relative to a prior
// history state. The shared body is `{len}:{feature_key}:{previous_state_id}`;
// the entity kinds (edge/face/body) append `:{slot}`, and the state key stops
// at the body.

/// The shared body of a history-input key: the feature key length-prefixed and
/// joined to `previous_state_id` by colons.
pub(crate) fn history_input_prefix(
    feature_key: &cadmpeg_ir::ids::IdentityKey,
    previous_state_id: impl Into<cadmpeg_ir::ids::IdentityKey>,
) -> cadmpeg_ir::ids::IdentityKey {
    cadmpeg_ir::ids::IdentityKey::from(feature_key.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .then(feature_key)
        .colon(previous_state_id)
}

/// The [`history_input_prefix`] of `feature`'s key relative to
/// `previous_state_id`.
pub(crate) fn feature_input_prefix(
    feature: &cadmpeg_ir::design::ids::FeatureId,
    previous_state_id: i64,
) -> cadmpeg_ir::ids::IdentityKey {
    history_input_prefix(&feature.key(), previous_state_id)
}

/// The history-input state key for a `prefix` from [`history_input_prefix`].
pub(crate) fn history_input_state_id(
    prefix: &cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::FeatureInputTopologyId {
    cadmpeg_ir::ids::FeatureInputTopologyId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "history-input", "state"),
        prefix.clone(),
    )
}

/// The history-input face key for `slot` under a `prefix`.
pub(crate) fn history_input_face_id(
    prefix: &cadmpeg_ir::ids::IdentityKey,
    slot: impl Into<cadmpeg_ir::ids::IdentityKey>,
) -> cadmpeg_ir::ids::HistoricalFaceId {
    cadmpeg_ir::ids::HistoricalFaceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "history-input", "face"),
        prefix.clone().colon(slot),
    )
}

// --- native design-record keys ---------------------------------------------
//
// Native design records are keyed `f3d:{scope}:{kind}#{offset}`, where `scope`
// is the escaped archive stream name and `offset` is the record's byte offset
// or index within that stream.

/// The native scope key for an archive entry or stream `name`.
pub(crate) fn native_scope(name: &str) -> String {
    format!("f3d:{}", identity_key_component(name))
}

/// Compare an encoded identity component with source text without allocating.
/// The `@` that qualifies the scope of an archive member's record matches
/// itself.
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

/// Compare an escaped native scope without materializing the encoded entry name.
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

/// Build one record ID in an archive-entry-qualified native scope.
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

/// The native ordered Design feature-timeline key in an already encoded
/// `f3d:` stream scope.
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
