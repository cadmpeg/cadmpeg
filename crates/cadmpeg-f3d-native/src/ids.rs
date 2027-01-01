// SPDX-License-Identifier: Apache-2.0
//! The `f3d:` URN identifier scheme.
//!
//! Segment vocabulary, separators, ordering, escaping, and `#{len}:{key}`
//! length-prefixes. Callers build IDs through the named functions below.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::{percent_decoded, percent_decodes_to};

pub const SCHEME_PREFIX: &str = "f3d:";

pub const ID_FORMAT: cadmpeg_asm::ids::IdFormat = cadmpeg_asm::asm_format!("f3d");

pub const DEFAULT_STREAM: &str = "f3d:design";

#[inline]
fn rsplit_once_ascii(s: &str, needle: u8) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut i = bytes.len();
    while i > 0 {
        i = i.checked_sub(1)?;
        if bytes[i] == needle {
            let after = i.checked_add(1)?;
            return Some((s.get(..i)?, s.get(after..)?));
        }
    }
    None
}

#[inline]
pub fn native_stream(id: &str) -> Option<&str> {
    let prefix_len = if id.starts_with(SCHEME_PREFIX) {
        SCHEME_PREFIX.len()
    } else {
        0
    };
    let (scope, _) = id[prefix_len..].split_once(':')?;
    id.get(..prefix_len.checked_add(scope.len())?)
}

/// Returns the sole item in `items` belonging to `stream` that satisfies `matches`.
pub fn sole_in_stream<'a, T>(
    stream: &str,
    items: &'a [T],
    item_id: impl Fn(&T) -> &str,
    mut matches: impl FnMut(&T) -> bool,
) -> Option<&'a T> {
    let mut matching = items
        .iter()
        .filter(|item| native_stream(item_id(item)) == Some(stream) && matches(item));
    let item = matching.next()?;
    matching.next().is_none().then_some(item)
}

/// Parse a signed ASCII decimal integer with exact `str::parse::<i64>` semantics.
#[inline]
pub fn parse_ascii_i64(bytes: &[u8]) -> Option<i64> {
    let (neg, digits) = match bytes {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        rest => (false, rest),
    };
    if digits.is_empty() {
        return None;
    }
    let mut acc: i64 = 0;
    if neg {
        for &b in digits {
            if !b.is_ascii_digit() {
                return None;
            }
            acc = acc
                .checked_mul(10)?
                .checked_sub(i64::from(b.checked_sub(b'0')?))?;
        }
    } else {
        for &b in digits {
            if !b.is_ascii_digit() {
                return None;
            }
            acc = acc
                .checked_mul(10)?
                .checked_add(i64::from(b.checked_sub(b'0')?))?;
        }
    }
    Some(acc)
}

pub fn member_key(id: &str) -> Option<&str> {
    id.starts_with(SCHEME_PREFIX)
        .then(|| cadmpeg_ir::ids::component::key(id))
        .flatten()
}

/// Whether `id` is an identity of the root file.
pub fn is_root_identity(id: &str) -> bool {
    id.starts_with(SCHEME_PREFIX) && member_key(id).is_none()
}

pub fn qualify(id: &str, key: &str) -> Option<String> {
    id.starts_with(SCHEME_PREFIX)
        .then(|| cadmpeg_ir::ids::component::qualify(id, key))
        .flatten()
}

pub fn derived(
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

pub fn member_definition_id(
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

pub const MEMBER_DEFINITION_SCOPE: &str = "xref:product-definition#";

pub fn member_definition_key(id: &str) -> Option<&str> {
    let local = id.strip_prefix(SCHEME_PREFIX)?;
    let local = local.split_once('@').map_or(local, |(_, local)| local);
    local.strip_prefix(MEMBER_DEFINITION_SCOPE)
}

pub fn is_member_identity(id: &str) -> bool {
    member_key(id).is_some() || member_definition_key(id).is_some()
}

/// Whether `id` is the design row in which an archive member states itself. The
/// `File` definition of the member holds that identity.
pub fn is_member_own_design(id: &str) -> bool {
    id.ends_with("@xref:design#0")
}

pub fn same_native_occurrence(left: &str, right: &str) -> bool {
    member_key(left) == member_key(right)
}

#[inline]
pub fn design_segment(id: &str) -> Option<&str> {
    let stream = native_stream(id)?;
    let (segment, entry) = rsplit_once_ascii(stream, b'/')?;
    matches!(entry, META_STREAM | BULK_STREAM).then_some(segment)
}

pub const FILE_SOURCE_IMAGE_ID: &str = "f3d:file:source-image#0";

pub const DESIGN_INTENT_FAILURE_ID: &str = "f3d:design:intent-failure#0";

pub fn file_source_image_id() -> cadmpeg_ir::ids::UnknownId {
    cadmpeg_ir::ids::UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "file", "source-image"),
        cadmpeg_ir::identity_key!("0"),
    )
}

pub const ARCHIVE_PRODUCT_DEFINITION_ID: &str = "f3d:archive:product-definition#0";

pub const FILE_ROOT_DEFINITION_ID: &str = "f3d:model:product-definition#root";

pub fn archive_product_definition_id() -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "archive", "product-definition"),
        cadmpeg_ir::identity_key!("0"),
    )
}

pub fn brep_face_id(index: impl Into<cadmpeg_ir::ids::IdentityKey>) -> cadmpeg_ir::ids::FaceId {
    cadmpeg_ir::ids::FaceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "brep", "entity"),
        index,
    )
}

pub fn appearance_id(key: cadmpeg_ir::ids::IdentityKey) -> cadmpeg_ir::ids::AppearanceId {
    cadmpeg_ir::ids::AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "design", "appearance"),
        key,
    )
}

pub fn physical_material_id(
    key: cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::PhysicalMaterialId {
    cadmpeg_ir::ids::PhysicalMaterialId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "design", "physical-material"),
        key,
    )
}

pub fn body_mass_properties_id(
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

pub fn body_appearance_binding_id(
    entity_suffix: u64,
    visual_guid: cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::AppearanceBindingId {
    let key = cadmpeg_ir::ids::IdentityKey::from(entity_suffix).colon(visual_guid);
    cadmpeg_ir::ids::AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "appearance", "body"),
        key,
    )
}

fn appearance_binding_id(
    namespace: &cadmpeg_ir::ids::IdentityNamespace,
    prefix: &str,
    visual_guid: cadmpeg_ir::ids::IdentityKey,
    face: Option<&cadmpeg_ir::ids::FaceId>,
) -> Result<cadmpeg_ir::ids::AppearanceBindingId, cadmpeg_ir::ids::IdentityError> {
    let prefix = cadmpeg_ir::ids::IdentityKeyTail::try_new(prefix)?;
    let mut key = cadmpeg_ir::identity_key!(":")
        .with_prefix(&prefix)
        .then(visual_guid);
    if let Some(face) = face {
        key = key.colon(length_prefixed(face.as_str()));
    }
    Ok(cadmpeg_ir::ids::AppearanceBindingId::compose(
        namespace, key,
    ))
}

pub fn assignment_appearance_binding_id(
    entity_id: &str,
    visual_guid: cadmpeg_ir::ids::IdentityKey,
) -> Result<cadmpeg_ir::ids::AppearanceBindingId, cadmpeg_ir::ids::IdentityError> {
    appearance_binding_id(
        &cadmpeg_ir::identity_namespace!("f3d", "appearance", "binding"),
        entity_id,
        visual_guid,
        None,
    )
}

pub fn occurrence_appearance_binding_id(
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

pub fn face_appearance_binding_id(
    face_guid: &str,
    visual_guid: cadmpeg_ir::ids::IdentityKey,
    face: &cadmpeg_ir::ids::FaceId,
) -> Result<cadmpeg_ir::ids::AppearanceBindingId, cadmpeg_ir::ids::IdentityError> {
    appearance_binding_id(
        &cadmpeg_ir::identity_namespace!("f3d", "appearance", "face"),
        face_guid,
        visual_guid,
        Some(face),
    )
}

/// The prefix that qualifies the scope of `stream`: the component key with its
/// `@`, or no text for the root file.
pub fn document_prefix(stream: &str) -> &str {
    match member_key(stream) {
        Some(key) => &stream[SCHEME_PREFIX.len()..][..=key.len()],
        None => "",
    }
}

pub fn history_prefix(definition: &str) -> String {
    match member_definition_key(definition) {
        Some(key) => format!("{key}@"),
        None => document_prefix(definition).to_owned(),
    }
}

pub const FLAT_PATTERN_FOLDER: &str = "FlatPatternAssetSubType/";

pub fn is_flat_pattern_stream(stream: &str) -> bool {
    let local = stream.strip_prefix(SCHEME_PREFIX).unwrap_or(stream);
    local
        .strip_prefix(document_prefix(stream))
        .is_some_and(|scope| scope.starts_with(FLAT_PATTERN_FOLDER))
}

pub fn identity_key_component(value: &str) -> String {
    cadmpeg_ir::ids::IdentityKeyTail::percent_encode(value)
        .as_str()
        .to_owned()
}

pub fn brep_entity_id(index: impl std::fmt::Display) -> String {
    format!("f3d:brep:entity#{index}")
}

pub fn occurrence_id(key: cadmpeg_ir::ids::IdentityKey) -> cadmpeg_ir::ids::OccurrenceId {
    cadmpeg_ir::ids::OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "occurrence"),
        key,
    )
}

pub fn stream_scoped_key(
    stream: &str,
    key: cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::IdentityKey {
    cadmpeg_ir::identity_key!("stream")
        .with_hex_bytes(stream.as_bytes())
        .colon(key)
}

pub fn length_prefixed(value: &str) -> cadmpeg_ir::ids::IdentityKey {
    let value = cadmpeg_ir::ids::IdentityKeyTail::percent_encode(value);
    cadmpeg_ir::ids::IdentityKey::from(value.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&value)
}

fn xref_occurrence_key(
    reference_ordinal: u32,
    occurrence_ordinal: u32,
) -> cadmpeg_ir::ids::IdentityKey {
    cadmpeg_ir::identity_key!("xref")
        .dash(reference_ordinal)
        .dash(occurrence_ordinal)
}

fn nested_occurrence_key(
    parent: &cadmpeg_ir::ids::OccurrenceId,
    child: cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(
        cadmpeg_ir::ids::Identity::from(parent.clone())
            .key()
            .colon(child),
    )
}

pub fn neutral_xref_occurrence_id(
    reference_ordinal: u32,
    occurrence_ordinal: u32,
) -> cadmpeg_ir::ids::OccurrenceId {
    occurrence_id(xref_occurrence_key(reference_ordinal, occurrence_ordinal))
}

pub fn nested_xref_occurrence_id(
    parent: &cadmpeg_ir::ids::OccurrenceId,
    reference_ordinal: u32,
    occurrence_ordinal: u32,
) -> cadmpeg_ir::ids::OccurrenceId {
    nested_occurrence_key(
        parent,
        xref_occurrence_key(reference_ordinal, occurrence_ordinal),
    )
}

pub fn neutral_component_record_id(
    stream: &str,
    record_index: u64,
) -> cadmpeg_ir::ids::ProductDefinitionId {
    cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "component"),
        stream_scoped_key(stream, cadmpeg_ir::ids::IdentityKey::from(record_index)),
    )
}

pub const STORED_FRAME_GROUP_SUFFIX: &str = ":product-definition#stored-frame";

pub fn is_stored_frame_group(id: &cadmpeg_ir::ids::ProductDefinitionId) -> bool {
    [STORED_FRAME_GROUP_SUFFIX, "/stored-frame"]
        .iter()
        .any(|suffix| id.as_str().ends_with(suffix))
}

pub fn nested_occurrence_id(
    parent: &cadmpeg_ir::ids::OccurrenceId,
    own: &cadmpeg_ir::ids::OccurrenceId,
) -> cadmpeg_ir::ids::OccurrenceId {
    nested_occurrence_key(parent, cadmpeg_ir::ids::Identity::from(own.clone()).key())
}

pub fn assembly_group_member(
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

pub fn feature_input_topology_id(
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    previous_state_id: i64,
) -> cadmpeg_ir::ids::FeatureInputTopologyId {
    history_input_state_id(&feature_input_prefix(feature_id, previous_state_id))
}

pub fn configuration_entry_id(
    entry_name: &str,
    scope: &cadmpeg_ir::ids::IdentityComponent,
) -> String {
    format!(
        "f3d:{}:entry#{}",
        scope.as_str(),
        identity_key_component(entry_name)
    )
}

pub fn neutral_configuration_id(
    entry_name: &str,
    row_id: &str,
) -> cadmpeg_ir::design::ids::ConfigurationId {
    configuration_id(
        &cadmpeg_ir::identity_namespace!("f3d", "configuration", "variant"),
        entry_name,
        row_id,
    )
}

pub fn configuration_id(
    namespace: &cadmpeg_ir::ids::IdentityNamespace,
    entry_name: &str,
    row_id: &str,
) -> cadmpeg_ir::design::ids::ConfigurationId {
    let key = length_prefixed(entry_name).then(length_prefixed(row_id));
    cadmpeg_ir::design::ids::ConfigurationId::compose(namespace, key)
}

pub fn neutral_sheet_metal_rule_id(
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

pub fn neutral_feature_id_parts(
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

pub fn neutral_asset_id(entry_name: &str) -> cadmpeg_ir::assets::AssetId {
    cadmpeg_ir::assets::AssetId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "asset"),
        length_prefixed(entry_name),
    )
}

pub fn neutral_parameter_id_of(
    record_id: &str,
    record_index: u32,
) -> cadmpeg_ir::design::ids::ParameterId {
    neutral_parameter_id_parts(
        native_stream(record_id).unwrap_or(DEFAULT_STREAM),
        record_index,
    )
}

pub fn neutral_parameter_id_parts(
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

pub trait SketchIdSpace {
    type EntityId;
    fn as_str(&self) -> &str;
    fn entity_namespace() -> cadmpeg_ir::ids::IdentityNamespace;
    fn compose_entity(
        namespace: &cadmpeg_ir::ids::IdentityNamespace,
        key: cadmpeg_ir::ids::IdentityKey,
    ) -> Self::EntityId;
}

impl SketchIdSpace for cadmpeg_ir::design::ids::SketchId {
    type EntityId = cadmpeg_ir::design::ids::SketchEntityId;

    fn as_str(&self) -> &str {
        Self::as_str(self)
    }

    fn entity_namespace() -> cadmpeg_ir::ids::IdentityNamespace {
        cadmpeg_ir::identity_namespace!("f3d", "model", "sketch-entity")
    }

    fn compose_entity(
        namespace: &cadmpeg_ir::ids::IdentityNamespace,
        key: cadmpeg_ir::ids::IdentityKey,
    ) -> Self::EntityId {
        cadmpeg_ir::design::ids::SketchEntityId::compose(namespace, key)
    }
}

impl SketchIdSpace for cadmpeg_ir::design::ids::SpatialSketchId {
    type EntityId = cadmpeg_ir::design::ids::SpatialSketchEntityId;

    fn as_str(&self) -> &str {
        Self::as_str(self)
    }

    fn entity_namespace() -> cadmpeg_ir::ids::IdentityNamespace {
        cadmpeg_ir::identity_namespace!("f3d", "model", "spatial-sketch-entity")
    }

    fn compose_entity(
        namespace: &cadmpeg_ir::ids::IdentityNamespace,
        key: cadmpeg_ir::ids::IdentityKey,
    ) -> Self::EntityId {
        cadmpeg_ir::design::ids::SpatialSketchEntityId::compose(namespace, key)
    }
}

fn sketch_entity_id<S: SketchIdSpace>(
    sketch: &S,
    key: impl FnOnce(&str) -> cadmpeg_ir::ids::IdentityKey,
) -> S::EntityId {
    let (namespace, sketch) = derived(sketch.as_str(), S::entity_namespace());
    S::compose_entity(&namespace, key(&sketch))
}

fn sketch_tagged_id<S: SketchIdSpace>(
    sketch: &S,
    tag: cadmpeg_ir::ids::IdentityKey,
    id: u64,
) -> S::EntityId {
    sketch_entity_id(sketch, |sketch| sketch_entity_tagged(sketch, tag, id))
}

pub fn neutral_sketch_point_id<S: SketchIdSpace>(sketch: &S, persistent_id: u64) -> S::EntityId {
    sketch_tagged_id(sketch, cadmpeg_ir::identity_key!("p"), persistent_id)
}

pub fn neutral_sketch_curve_id<S: SketchIdSpace>(
    sketch: &S,
    primary_id: u64,
    secondary_id: u64,
) -> S::EntityId {
    sketch_entity_id(sketch, |sketch| {
        sketch_entity_curve(sketch, primary_id, secondary_id)
    })
}

pub fn neutral_sketch_text_id(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    persistent_id: u64,
) -> cadmpeg_ir::design::ids::SketchEntityId {
    sketch_tagged_id(sketch, cadmpeg_ir::identity_key!("t"), persistent_id)
}

pub fn neutral_sketch_record_id<S: SketchIdSpace>(sketch: &S, record_index: u32) -> S::EntityId {
    sketch_tagged_id(
        sketch,
        cadmpeg_ir::identity_key!("x"),
        u64::from(record_index),
    )
}

pub fn neutral_spatial_sketch_surface_id(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    persistent_id: u64,
) -> cadmpeg_ir::design::ids::SpatialSketchEntityId {
    sketch_tagged_id(sketch, cadmpeg_ir::identity_key!("s"), persistent_id)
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

pub fn neutral_sketch_constraint_id(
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

pub fn neutral_dimension_constraint_id(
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

pub fn history_input_prefix(
    feature_key: &cadmpeg_ir::ids::IdentityKey,
    previous_state_id: impl Into<cadmpeg_ir::ids::IdentityKey>,
) -> cadmpeg_ir::ids::IdentityKey {
    cadmpeg_ir::ids::IdentityKey::from(feature_key.as_str().len())
        .then(cadmpeg_ir::identity_key!(":"))
        .then(feature_key)
        .colon(previous_state_id)
}

pub fn feature_input_prefix(
    feature: &cadmpeg_ir::design::ids::FeatureId,
    previous_state_id: i64,
) -> cadmpeg_ir::ids::IdentityKey {
    history_input_prefix(&feature.key(), previous_state_id)
}

pub fn history_input_state_id(
    prefix: &cadmpeg_ir::ids::IdentityKey,
) -> cadmpeg_ir::ids::FeatureInputTopologyId {
    cadmpeg_ir::ids::FeatureInputTopologyId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "history-input", "state"),
        prefix.clone(),
    )
}

pub fn history_input_face_id(
    prefix: &cadmpeg_ir::ids::IdentityKey,
    slot: impl Into<cadmpeg_ir::ids::IdentityKey>,
) -> cadmpeg_ir::ids::HistoricalFaceId {
    cadmpeg_ir::ids::HistoricalFaceId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "history-input", "face"),
        prefix.clone().colon(slot),
    )
}

pub fn native_scope(name: &str) -> String {
    format!("f3d:{}", identity_key_component(name))
}

/// The archive entry name that a native stream states, behind the key of its
/// member where it has one. The inverse of [`native_scope`].
pub fn stream_entry_name(stream: &str) -> Option<String> {
    percent_decoded(stream.strip_prefix(SCHEME_PREFIX)?)
}

const META_STREAM: &str = "MetaStream.dat";
const BULK_STREAM: &str = "BulkStream.dat";

/// Whether an entry name or a native stream is that of a `MetaStream.dat`.
pub fn is_meta_stream(name: &str) -> bool {
    name.ends_with(META_STREAM)
}

/// The name or native stream of the `MetaStream.dat` beside a `BulkStream.dat`.
pub fn meta_stream_name(bulk: &str) -> Option<String> {
    Some(format!("{}{META_STREAM}", bulk.strip_suffix(BULK_STREAM)?))
}

/// Whether two names, or two native streams, are the `MetaStream.dat` and the
/// `BulkStream.dat` of one segment.
pub fn are_paired_streams(meta: &str, bulk: &str) -> bool {
    meta.strip_suffix(META_STREAM)
        .is_some_and(|prefix| bulk.strip_prefix(prefix) == Some(BULK_STREAM))
}

/// Whether `stream` is the native stream of the `MetaStream.dat` beside the
/// `BulkStream.dat` that [`stream_entry_name`] gives as `bulk`.
pub fn meta_stream_pairs_entry(stream: &str, bulk: &str) -> bool {
    stream
        .strip_prefix(SCHEME_PREFIX)
        .and_then(|scope| scope.strip_suffix(META_STREAM))
        .zip(bulk.strip_suffix(BULK_STREAM))
        .is_some_and(|(encoded, prefix)| percent_decodes_to(encoded, prefix))
}

pub fn native_scope_matches(stream: &str, entry: &str) -> bool {
    stream
        .strip_prefix(SCHEME_PREFIX)
        .map(|local| local.split_once('@').map_or(local, |(_, scope)| scope))
        .is_some_and(|scope| percent_decodes_to(scope, entry))
}

pub fn native_scoped_id(scope: &str, kind: &str, key: impl std::fmt::Display) -> String {
    format!("{}:{kind}#{key}", native_scope(scope))
}

/// Macro defining one `f3d:{scope}:{kind}#{offset}` native-record builder.
macro_rules! native_record_id {
    ($(#[$meta:meta])* $name:ident, $kind:literal) => {
        $(#[$meta])*
        pub fn $name(scope: &str, offset: impl std::fmt::Display) -> String {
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
    native_design_feature_timeline_id,
    "design-feature-timeline"
);
native_record_id!(
    /// The native Design component naming-space binding key.
    native_design_component_naming_space_id,
    "design-component-naming-space"
);

pub fn native_design_feature_timeline_id_in_stream(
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
    native_persistent_reference_id,
    "persistent-reference"
);
native_record_id!(
    /// The native lost-edge-reference record key.
    native_lost_edge_reference_id,
    "lost-edge-reference"
);
native_record_id!(
    /// The native design-type record key.
    native_design_type_id,
    "design-type"
);
native_record_id!(
    /// The native design-record-header record key.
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
    native_mesh_body_id,
    "mesh-body"
);
native_record_id!(
    /// The native design-body-member record key.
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
    use super::{face_appearance_binding_id, same_native_occurrence};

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
    fn native_scope_matches_accepts_literal_at_after_member_prefix() {
        assert!(super::native_scope_matches(
            "f3d:member@dir@1/BulkStream.dat",
            "dir@1/BulkStream.dat",
        ));
        assert!(super::native_scope_matches(
            "f3d:member@dir%401/BulkStream.dat",
            "dir@1/BulkStream.dat",
        ));
        assert!(!super::native_scope_matches(
            "f3d:member@dir@1/BulkStream.dat",
            "dir@2/BulkStream.dat",
        ));
    }

    #[test]
    fn native_stream_stops_at_first_colon_after_scheme() {
        assert_eq!(
            super::native_stream("f3d:design:feature#1:2"),
            Some("f3d:design"),
        );
        assert_eq!(
            super::native_stream(
                "f3d:appearance:face#face-guid:visual-guid:27:f3d%3Abrep/path%3Aface%2312"
            ),
            Some("f3d:appearance"),
        );
        assert_eq!(super::native_stream("stream:act-entity#7"), Some("stream"),);
        assert_eq!(super::native_stream("f3d:design"), None);
        assert_eq!(super::native_stream("no_colon"), None);
    }
}
