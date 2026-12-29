// SPDX-License-Identifier: Apache-2.0
//! Format-neutral CAD document model ([`CadIr`]), codec traits, structural
//! diffing, canonical JSON I/O, and fidelity/loss reporting.
//!
//! [`CadIr`] stores units (millimetres and radians), tolerances, and flat
//! entity arenas connected by typed IDs. B-rep topology follows
//! `body -> region -> shell -> face -> loop -> coedge -> edge -> vertex`, with
//! geometry carriers referenced by ID. Additional arenas store product
//! definitions and occurrences, design features (including assembly joints),
//! tessellation, presentation, appearances, source attributes, native
//! namespaces, and [`UnknownRecord`] payloads.
//!
//! Build documents from [`CadIr::empty`], call [`CadIr::finalize`] for
//! canonical ID ordering, and validate with `cadmpeg_check::validate`.
//! Serialize with [`CadIr::to_canonical_json`], deserialize with
//! [`CadIr::read`], and compare structurally with [`diff()`].
//!
//! Codecs implement [`CodecBackend`]; callers use the sealed [`Codec`] trait
//! for detection, container inspection, and decoding into [`DecodeResult`].
//! [`DecodeFailure`] separates backend [`cadmpeg_core::CodecError`] values from
//! strict-policy refusals that keep the completed report. Partial transfer and
//! diagnostics are reported via [`report::decode::DecodeReport`] and
//! [`report::loss::LossNote`]. [`Annotations`] tracks per-entity provenance and
//! exactness (omitted exactness implies byte-exact).

extern crate self as cadmpeg_ir;

#[macro_use]
mod identity_rewrite;

pub mod annotations;
pub mod appearance;
mod arena_records;
#[doc(hidden)]
pub mod arenas;
pub mod assets;
pub mod attributes;
pub mod bounds;
pub mod brep;
pub(crate) mod bytes;
pub mod changes;
pub mod codec;
pub mod compare;
pub mod container;

pub mod declared_measures;
pub mod design;
pub mod diff;
pub mod disjoint_set;
pub mod display;
pub mod document;
pub mod document_digest;
pub mod drawings;
#[doc(hidden)]
pub mod eval;
pub mod examples;
pub mod geometry;
#[doc(hidden)]
pub mod give_up;
pub mod hash;

pub mod identity_hash;
pub mod ids;
#[doc(hidden)]
pub mod index;
#[doc(hidden)]
pub mod json_text;
pub mod math;
pub mod members;
pub mod native;
pub mod native_refs;
#[doc(hidden)]
pub mod normalize;
pub mod numeric;
mod one_zero;
pub mod part21;
mod past_bounds;
pub mod physics;
pub mod pmi;
pub mod point_cloud;
pub mod presentation;
pub mod process;
pub mod products;
mod provenance;
#[doc(hidden)]
pub mod queries;
pub mod read;
pub mod references;
pub mod report;
pub mod scalar;
pub mod schema;
pub mod source_fidelity;
pub mod structural_order;
pub mod subd;
pub mod tessellation;
pub mod topology;
pub mod transform;
pub mod units;
pub mod up_axis;
pub mod views;

pub use annotations::{AnnotationBuilder, Annotations, ExactnessNote};
pub use cadmpeg_core::codec_id;
pub use codec::{Codec, CodecBackend, Confidence, DecodeFailure, DecodeOptions, DecodeResult};
pub use container::{ContainerKind, ContainerSummary};
pub use design::nested_override::RepresentationRef;
pub use design::parameter::{FitStandard, FitZone, LimitsAndFits};
pub use diff::{
    diff, ArenaDiff, ArenaKind, AttributeChange, DialectsChange, IrDiff, ModifiedEntity,
    NonEmptyFields, SourceDiff,
};
pub use document::{ArenaHome, ArenaName, CadIr, ScopeViolation, IR_VERSION};
pub use ids::{is_valid_identity, IdentityError};
pub use native::unknown::{NativeUnknownRecord, UnknownRecord};
pub use native::{
    LossCount, Native, NativeConvertError, NativeField, NativeNamespace, NativeRecord,
};
pub use pmi::{
    AngleSelection, DatumReference, DatumTargetForm, DimensionDisplay, DimensionModifier,
    GeometricToleranceKind, MeasuredAlong, MeasuredIn, Placement, PmiAnnotation, PmiDefinition,
    PmiDimension, PmiDimensionKind, PmiQuantity, PmiTarget, PmiValue, Presentation,
    PresentationForm, TextStyle, ViewElementRef,
};
pub use presentation::{PresentationItem, PresentationLayer};
pub use products::{
    GeneratedFrom, InstanceBodies, JointId, ListedContent, MemberAction, MemberRule, Occurrence,
    ProductDefinition, ProductDefinitionKind, Representation, RepresentationContent,
    RepresentationDetail, RepresentationMember, Storage,
};
/// Source location attached to a [`report::loss::LossNote`].
pub use provenance::{
    AnnotationLocation, AnnotationProvenance, EmptyStreamName, Exactness, ExternalDocument,
    Provenance, SourceGeometryRole, SourceLocation, SourceMeta, SourceObjectAssociation,
    SourceProvenance, StaticStreamName, StreamName,
};
pub use read::{CadirRead, ReadFailure, ReadOptions};

pub use report::CensusKey;
pub use source_fidelity::{
    decode_sidecar_path, DecodeSidecar, DecodeSidecarParseError, RetainedBytes,
    RetainedSourceRecord, SourceFidelity,
};
pub use subd::{
    SubdEdge, SubdEdgeTag, SubdEdgeUse, SubdFace, SubdFaceSide, SubdGripDirection, SubdGripWedge,
    SubdPlaneFrame, SubdRadialMapSelector, SubdRadialSymmetryMap, SubdScheme, SubdSecondaryGrip,
    SubdSurface, SubdSymmetry, SubdSymmetryKind, SubdVertex, SubdVertexGripLayout, SubdVertexTag,
};

pub mod unknown;

/// The JSON Schema of the current [`CadIr`] representation: the pretty JSON
/// text of `cadir_json_schema()`, which requires the `schema` feature.
pub const CADIR_JSON_SCHEMA: &str = include_str!("../schema/cadir.schema.json");

/// The JSON Schema of the decode sidecar (`<stem>.fidelity.json`): the pretty
/// JSON text of `decode_sidecar_json_schema()`, which requires the `schema`
/// feature.
pub const DECODE_SIDECAR_JSON_SCHEMA: &str = include_str!("../schema/decode-sidecar.schema.json");

/// Generate the JSON Schema for the current [`CadIr`] representation.
///
/// Requires the `schema` feature.
#[cfg(feature = "schema")]
pub fn cadir_json_schema() -> schemars::Schema {
    wire_schema::<CadIr>()
}

/// Generate the JSON Schema for the decode sidecar (`<stem>.fidelity.json`).
///
/// Requires the `schema` feature.
#[cfg(feature = "schema")]
pub fn decode_sidecar_json_schema() -> schemars::Schema {
    wire_schema::<source_fidelity::DecodeSidecar>()
}

/// The schema of `T`'s JSON form, its definitions sorted by name. A member
/// that its object does not require is omitted for `None` and is never `null`
/// (§2.5); a list element, an array element, and a map value keep their
/// `null`.
#[cfg(feature = "schema")]
fn wire_schema<T: schemars::JsonSchema>() -> schemars::Schema {
    let mut schema = schemars::generate::SchemaSettings::draft2020_12()
        .with_transform(schemars::transform::RecursiveTransform(
            omit_null_from_optional_members,
        ))
        .into_generator()
        .into_root_schema_for::<T>();
    if let Some(serde_json::Value::Object(defs)) = schema.get_mut("$defs") {
        defs.sort_keys();
    }
    schema
}

#[cfg(feature = "schema")]
fn omit_null_from_optional_members(schema: &mut schemars::Schema) {
    use serde_json::Value;

    let Some(object) = schema.as_object_mut() else {
        return;
    };
    let required = match object.get("required") {
        Some(Value::Array(names)) => names.clone(),
        _ => Vec::new(),
    };
    let Some(Value::Object(members)) = object.get_mut("properties") else {
        return;
    };
    for (name, member) in members.iter_mut() {
        if let Value::Object(member) = member {
            if !required.iter().any(|required| required == name.as_str()) {
                omit_null(member);
            }
        }
    }
}

/// Remove the `null` arm that `schemars` gives an `Option`: from a `type`
/// list, from an `enum`, or from an `anyOf`, whose one remaining arm then
/// becomes the member's schema.
#[cfg(feature = "schema")]
fn omit_null(member: &mut serde_json::Map<String, serde_json::Value>) {
    use serde_json::Value;

    if let Some(Value::Array(kinds)) = member.get_mut("type") {
        kinds.retain(|kind| kind != "null");
        if let [kind] = kinds.as_slice() {
            let kind = kind.clone();
            member.insert("type".into(), kind);
        }
    }
    if let Some(Value::Array(values)) = member.get_mut("enum") {
        values.retain(|value| !value.is_null());
        if let [value] = values.as_slice() {
            let value = value.clone();
            member.retain(|key, _| key != "enum");
            member.insert("const".into(), value);
        }
    }
    let null = |arm: &Value| arm.get("type").and_then(Value::as_str) == Some("null");
    let Some(Value::Array(arms)) = member.get_mut("anyOf") else {
        return;
    };
    if !arms.iter().any(null) {
        return;
    }
    arms.retain(|arm| !null(arm));
    if let [Value::Object(arm)] = arms.as_slice() {
        let arm = arm.clone();
        if arm
            .keys()
            .all(|key| key == "anyOf" || !member.contains_key(key))
        {
            member.retain(|key, _| key != "anyOf");
            member.extend(arm);
        }
    }
}

#[cfg(feature = "schema")]
pub(crate) fn schema_name_mapped(
    prefix: &str,
    parts: &[(&str, &[(&str, &str)])],
) -> std::borrow::Cow<'static, str> {
    let mut name = String::from(prefix);
    for (raw, renames) in parts {
        let mapped = renames
            .iter()
            .find_map(|(from, to)| (*from == *raw).then_some(*to))
            .unwrap_or(raw);
        name.push('_');
        name.push_str(mapped);
    }
    name.into()
}

#[cfg(feature = "schema")]
pub(crate) fn constrained_json_schema<T: schemars::JsonSchema>(
    generator: &mut schemars::SchemaGenerator,
    description: &str,
    keyword: &str,
    limit: impl Into<serde_json::Value>,
) -> schemars::Schema {
    let mut schema = T::json_schema(generator);
    schema.insert("description".into(), description.into());
    schema.insert(keyword.into(), limit.into());
    schema
}

#[cfg(test)]
mod integration_tests;

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;

/// Reference edges used by graph queries.
#[doc(hidden)]
pub mod reference_walk;
/// Reproducible document fragments and stable finding signatures.
#[doc(hidden)]
pub mod repro;
/// The strings that a serialized value holds.
#[doc(hidden)]
pub mod string_values;
