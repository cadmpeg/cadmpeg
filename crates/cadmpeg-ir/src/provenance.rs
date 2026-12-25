// SPDX-License-Identifier: Apache-2.0
//! Provenance and exactness value types.
//!
//! [`Exactness`] classifies how an IR value relates to source bytes. Current
//! documents store exactness and source locations in
//! [`crate::annotations::Annotations`].

use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::Arc;

use crate::design::names::CodecId;
use std::fmt;

/// Whether source geometry is a standalone object or a support of another object.
/// Supports retain their mathematics when their owner cannot be projected; writers
/// must not promote them to standalone geometry merely because they are unused.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName, cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SourceGeometryRole {
    /// Geometry independently present in the source document.
    Independent,
    /// Geometry used to define another source object.
    Support,
}

/// The identity of the source object a point, carrier, cage, or tessellation
/// was read from, and nothing else: its name, colour, visibility, and layer
/// have their own homes (D21).
///
/// `format` identifies the source format. `object_id` is the source format's
/// native object identifier, not an IR arena identifier. `instance_path`
/// contains native instance identifiers in outermost-to-innermost order; an
/// empty path means that the object is not nested in an instance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SourceObjectAssociation {
    /// The codec of the source format.
    pub format: CodecId,
    /// Source ownership, when it can be established independently of projection.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_geometry_role"
    )]
    pub geometry_role: Option<SourceGeometryRole>,
    /// Native source object identifier.
    #[serde(deserialize_with = "deserialize_object_id")]
    pub object_id: cadmpeg_core::text::NonBlankString,
    /// Native instance identifiers from outermost to innermost.
    pub instance_path: Vec<String>,
}

crate::units::named_field!(
    deserialize_object_id,
    cadmpeg_core::text::NonBlankString,
    "object_id"
);

/// Provenance tag stored inline when matching a known static label, or as an
/// exact-fit boxed string otherwise.
///
/// The representation keeps `Option<AnnotationTag>` at 24 bytes (the same
/// inline size as `Option<String>`) with zero heap allocation for interned tags.
#[derive(Clone)]
pub struct AnnotationTag(AnnotationTagRepr);

#[derive(Clone)]
enum AnnotationTagRepr {
    Static(&'static str),
    Owned(Box<str>),
}

impl AnnotationTag {
    /// Intern `tag`, reusing a `'static` string slice for common labels.
    #[must_use]
    pub fn intern(tag: &str) -> Self {
        match Self::static_tag(tag) {
            Some(static_tag) => Self(AnnotationTagRepr::Static(static_tag)),
            None => Self(AnnotationTagRepr::Owned(Box::from(tag))),
        }
    }

    /// Intern an owned string, dropping the allocation when it matches a
    /// known static label.
    #[must_use]
    pub fn intern_owned(tag: String) -> Self {
        match Self::static_tag(tag.as_str()) {
            Some(static_tag) => Self(AnnotationTagRepr::Static(static_tag)),
            None => Self(AnnotationTagRepr::Owned(tag.into_boxed_str())),
        }
    }

    /// Borrow the tag text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match &self.0 {
            AnnotationTagRepr::Static(s) => s,
            AnnotationTagRepr::Owned(s) => s,
        }
    }

    fn static_tag(tag: &str) -> Option<&'static str> {
        Some(match tag {
            // Core CADIR / topology / geometry labels
            "body" => "body",
            "lump" => "lump",
            "region" => "region",
            "shell" => "shell",
            "subshell" => "subshell",
            "face" => "face",
            "loop" => "loop",
            "coedge" => "coedge",
            "edge" => "edge",
            "vertex" => "vertex",
            "point" => "point",
            "surface" => "surface",
            "curve" => "curve",
            "pcurve" => "pcurve",
            "subd" => "subd",
            "tessellation" => "tessellation",
            "appearance" => "appearance",
            "mesh" => "mesh",
            "solid" => "solid",
            "sheet" => "sheet",
            "wire" => "wire",
            "transform" => "transform",
            "attrib" => "attrib",
            "attribute" => "attribute",
            "record" => "record",
            "entity" => "entity",
            "support" => "support",
            "profile" => "profile",
            "sketch" => "sketch",
            "spatial_sketch" => "spatial_sketch",
            "sketch_entity" => "sketch_entity",
            "sketch_point" => "sketch_point",
            "sketch_curve" => "sketch_curve",
            "sketch_curve_link" => "sketch_curve_link",
            "sketch_constraint" => "sketch_constraint",
            "sketch_relation" => "sketch_relation",
            "sketch_surface" => "sketch_surface",
            "sketch_derivation" => "sketch_derivation",
            "sketch_geometry_group" => "sketch_geometry_group",
            "relation" => "relation",
            "plane" => "plane",
            "axis" => "axis",
            "frame" => "frame",
            "csys" => "csys",
            "datum" => "datum",
            "constraint" => "constraint",
            "dimension" => "dimension",
            "parameter" => "parameter",
            "number" => "number",
            "feature" => "feature",
            "operation" => "operation",
            "occurrence" => "occurrence",
            "component" => "component",
            "joint" => "joint",
            "line" => "line",
            "circle" => "circle",
            "ellipse" => "ellipse",
            "arc" => "arc",
            "polyline" => "polyline",
            "bspline" => "bspline",
            "nurbs" => "nurbs",
            "procedural" => "procedural",
            "procedural_surface" => "procedural_surface",
            "procedural_curve" => "procedural_curve",
            "procedural_support" => "procedural_support",
            "procedural_curve_child" => "procedural_curve_child",
            "delta" => "delta",
            "delta_state" => "delta_state",
            "history_stream" => "history_stream",
            "persistent_reference" => "persistent_reference",
            "persistent_design_link" => "persistent_design_link",
            "persistent_subentity_tag" => "persistent_subentity_tag",
            "construction_recipe" => "construction_recipe",
            "entity_change" => "entity_change",
            "BulletinBoard" => "BulletinBoard",
            "opaque_brep" => "opaque_brep",
            "object-record" => "object-record",
            "body-visibility" => "body-visibility",
            "derived" => "derived",
            "configuration" => "configuration",
            "design_body_members" => "design_body_members",
            "design_edge_operand" => "design_edge_operand",
            "design_entity_header" => "design_entity_header",
            "design_face_operand" => "design_face_operand",
            "design_face_source_group" => "design_face_source_group",
            "design_parameter" => "design_parameter",
            "design_parameter_companion" => "design_parameter_companion",
            "design_parameter_owner" => "design_parameter_owner",
            "design_parameter_scope" => "design_parameter_scope",
            "design_record_header" => "design_record_header",
            "design_sketch_placement" => "design_sketch_placement",
            "design_type" => "design_type",
            "design_dimension_annotation_frame" => "design_dimension_annotation_frame",
            "design_dimension_locus_group" => "design_dimension_locus_group",
            "design_dimension_locus_pair" => "design_dimension_locus_pair",
            "design_dimension_null_locus_pair" => "design_dimension_null_locus_pair",
            "BodiesRoot" => "BodiesRoot",
            "NEUTRON_Material_attrib_def" => "NEUTRON_Material_attrib_def",
            "GenericSchema" => "GenericSchema",
            "PrismOpaqueSchema" => "PrismOpaqueSchema",
            "PrismMetalSchema" => "PrismMetalSchema",
            "PrismLayeredSchema" => "PrismLayeredSchema",
            "PrismTransparentSchema" => "PrismTransparentSchema",
            "PhysMatSchema" => "PhysMatSchema",
            "ThermalSolidSchema" => "ThermalSolidSchema",
            "StructuralMetalSchema" => "StructuralMetalSchema",
            "StructuralGenericSchema" => "StructuralGenericSchema",
            "StructuralPlasticSchema" => "StructuralPlasticSchema",
            "MetalSchema" => "MetalSchema",
            "PlasticVinylSchema" => "PlasticVinylSchema",
            "tspline" => "tspline",
            // Common ACIS / ASM record names
            "tcoedge-coedge" => "tcoedge-coedge",
            "tedge-edge" => "tedge-edge",
            "tvertex-vertex" => "tvertex-vertex",
            "plane-surface" => "plane-surface",
            "cone-surface" => "cone-surface",
            "sphere-surface" => "sphere-surface",
            "torus-surface" => "torus-surface",
            "spline-surface" => "spline-surface",
            "mesh-surface" => "mesh-surface",
            "straight-curve" => "straight-curve",
            "ellipse-curve" => "ellipse-curve",
            "intcurve-curve" => "intcurve-curve",
            "ref_vt_edge" => "ref_vt_edge",
            "ref_vt_face" => "ref_vt_face",
            "ref_vt_vertex" => "ref_vt_vertex",
            "edge_continuities" => "edge_continuities",
            "edge_ownerships" => "edge_ownerships",
            "vertex_ownerships" => "vertex_ownerships",
            "face_native_keys" => "face_native_keys",
            "face_sidedness" => "face_sidedness",
            "lost_edge_references" => "lost_edge_references",
            "mesh_surface_sentinels" => "mesh_surface_sentinels",
            "tolerant_coedge_parameters" => "tolerant_coedge_parameters",
            "tolerant_edge_tails" => "tolerant_edge_tails",
            "tolerant_vertex_tails" => "tolerant_vertex_tails",
            "transform_hints" => "transform_hints",
            // Common feature / operation labels
            "extrude" => "extrude",
            "revolve" => "revolve",
            "sweep" => "sweep",
            "loft" => "loft",
            "fillet" => "fillet",
            "chamfer" => "chamfer",
            "hole" => "hole",
            "pattern" => "pattern",
            "mirror" => "mirror",
            "thicken" => "thicken",
            "boolean" => "boolean",
            "combine" => "combine",
            "split" => "split",
            "trim" => "trim",
            "extend" => "extend",
            "offset" => "offset",
            "draft" => "draft",
            "rib" => "rib",
            "web" => "web",
            "coil" => "coil",
            "thread" => "thread",
            "patch" => "patch",
            "stitch" => "stitch",
            "boundary" => "boundary",
            "intersection" => "intersection",
            "blend" => "blend",
            "pipe" => "pipe",
            "torus" => "torus",
            "cone" => "cone",
            "cylinder" => "cylinder",
            "sphere" => "sphere",
            "b_spline_surface" => "b_spline_surface",
            "b_spline_curve" => "b_spline_curve",
            "nurbs_surface" => "nurbs_surface",
            "nurbs_curve" => "nurbs_curve",
            // Common NX / JT / OM / STEP / IGES / Rhino / SolidWorks tags
            "OM_ENTITY_RECORD" => "OM_ENTITY_RECORD",
            "OM_DATA_BLOCK" => "OM_DATA_BLOCK",
            "OM_RECORD_AREA" => "OM_RECORD_AREA",
            "OM_AUDIT_TRAIL_ROW" => "OM_AUDIT_TRAIL_ROW",
            "OM_DATA_BLOCK_CONTROL_FORM" => "OM_DATA_BLOCK_CONTROL_FORM",
            "Attribute" => "Attribute",
            "Arrangement" => "Arrangement",
            "Number" => "Number",
            "FEATURE_OPERATION" => "FEATURE_OPERATION",
            "FEATURE_OPERATION_LABEL" => "FEATURE_OPERATION_LABEL",
            "FEATURE_OPERATION_RECORD" => "FEATURE_OPERATION_RECORD",
            "FEATURE_UNLABELED_OPERATION_RECORD" => "FEATURE_UNLABELED_OPERATION_RECORD",
            "FEATURE_SKETCH_RECORD" => "FEATURE_SKETCH_RECORD",
            "FEATURE_BODY_REFERENCE" => "FEATURE_BODY_REFERENCE",
            "FEATURE_INPUT_BLOCK" => "FEATURE_INPUT_BLOCK",
            "FEATURE_BOOLEAN_OPERATION" => "FEATURE_BOOLEAN_OPERATION",
            "EXPRESSION_DECLARATION" => "EXPRESSION_DECLARATION",
            "SKETCH" => "SKETCH",
            "INTERSECTION_PCURVE" => "INTERSECTION_PCURVE",
            "INTERSECTION" => "INTERSECTION",
            "BLEND_SURF" => "BLEND_SURF",
            "BLEND_BOUND" => "BLEND_BOUND",
            "OFFSET_SURF" => "OFFSET_SURF",
            "TRIMMED_CURVE" => "TRIMMED_CURVE",
            "SP_CURVE" => "SP_CURVE",
            "DELTAS_RECORD" => "DELTAS_RECORD",
            "DELTAS_INSTANCE" => "DELTAS_INSTANCE",
            "DELTAS_METADATA" => "DELTAS_METADATA",
            "DELTAS_RESIDUAL" => "DELTAS_RESIDUAL",
            "DELTAS_SCHEMA" => "DELTAS_SCHEMA",
            "DELTAS_TRANSMIT_HEADER" => "DELTAS_TRANSMIT_HEADER",
            "DELTAS_PARTITION_PREFIX" => "DELTAS_PARTITION_PREFIX",
            "DISPLAY_JT_SEGMENT" => "DISPLAY_JT_SEGMENT",
            "PARASOLID_GROUP_RECORD" => "PARASOLID_GROUP_RECORD",
            "UG_PART_SEGMENT_INDEX_ROW" => "UG_PART_SEGMENT_INDEX_ROW",
            "UG_PART_SEGMENT_STREAM_LINK" => "UG_PART_SEGMENT_STREAM_LINK",
            "UG_PART_SEGMENT_BODY_BINDING" => "UG_PART_SEGMENT_BODY_BINDING",
            "SEGMENT_BODY_LINEAGE_STATUS" => "SEGMENT_BODY_LINEAGE_STATUS",
            "complex_entity" => "complex_entity",
            "schema_identifier" => "schema_identifier",
            "implementation_level" => "implementation_level",
            "INSTANCE_DEFINITION_TABLE" => "INSTANCE_DEFINITION_TABLE",
            "moCompFace_c" => "moCompFace_c",
            "moCompEdge_c" => "moCompEdge_c",
            "moProfileFeature_c" => "moProfileFeature_c",
            "moICE_c" => "moICE_c",
            "moExtrusion_c" => "moExtrusion_c",
            "moRefPlane_c" => "moRefPlane_c",
            "moFlatPattern_c" => "moFlatPattern_c",
            "mo3DProfileFeature_c" => "mo3DProfileFeature_c",
            "moSketchBitmap_c" => "moSketchBitmap_c",
            "moPlaneRef_w" => "moPlaneRef_w",
            "moLineRef_w" => "moLineRef_w",
            "Fillet_c" => "Fillet_c",
            _ => return None,
        })
    }
}

impl fmt::Debug for AnnotationTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for AnnotationTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

impl std::ops::Deref for AnnotationTag {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl AsRef<str> for AnnotationTag {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl std::borrow::Borrow<str> for AnnotationTag {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq for AnnotationTag {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for AnnotationTag {}

impl PartialOrd for AnnotationTag {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for AnnotationTag {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl std::hash::Hash for AnnotationTag {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl PartialEq<str> for AnnotationTag {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for AnnotationTag {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for AnnotationTag {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<AnnotationTag> for str {
    fn eq(&self, other: &AnnotationTag) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<AnnotationTag> for &str {
    fn eq(&self, other: &AnnotationTag) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<AnnotationTag> for String {
    fn eq(&self, other: &AnnotationTag) -> bool {
        self.as_str() == other.as_str()
    }
}

impl From<&'static str> for AnnotationTag {
    fn from(tag: &'static str) -> Self {
        Self(AnnotationTagRepr::Static(tag))
    }
}

impl From<String> for AnnotationTag {
    fn from(tag: String) -> Self {
        Self::intern_owned(tag)
    }
}

impl From<std::borrow::Cow<'static, str>> for AnnotationTag {
    fn from(tag: std::borrow::Cow<'static, str>) -> Self {
        match tag {
            std::borrow::Cow::Borrowed(s) => Self(AnnotationTagRepr::Static(s)),
            std::borrow::Cow::Owned(s) => Self::intern_owned(s),
        }
    }
}

impl From<AnnotationTag> for String {
    fn from(tag: AnnotationTag) -> Self {
        match tag.0 {
            AnnotationTagRepr::Static(s) => s.to_owned(),
            AnnotationTagRepr::Owned(s) => s.into_string(),
        }
    }
}

impl Serialize for AnnotationTag {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for AnnotationTag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TagVisitor;

        impl serde::de::Visitor<'_> for TagVisitor {
            type Value = AnnotationTag;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a provenance tag string")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(AnnotationTag::intern(value))
            }

            fn visit_string<E: serde::de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(AnnotationTag::intern_owned(value))
            }
        }

        deserializer.deserialize_str(TagVisitor)
    }
}

/// Provenance for bytes identified by a typed location.
///
/// The location type distinguishes report provenance from a shared
/// annotation stream. Both forms share byte-offset and source-tag semantics
/// without admitting one form where the other is required.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance<Location, Offset = u64, Tag = String> {
    location: Location,
    /// Byte offset of the record within its source stream, when known.
    pub offset: Offset,
    /// Source record/class name/tag, when the decoder can attribute one.
    pub tag: Option<Tag>,
}

/// Name of a container stream inside a source format.
///
/// The empty string is not a stream name; the root stream is the absence of
/// one. Build a compile-time name with [`crate::stream_name!`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct StreamName(std::borrow::Cow<'static, str>);

#[cfg(feature = "schema")]
impl JsonSchema for StreamName {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "StreamName".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "Name of a container stream inside a source format.",
            "type": "string",
            "minLength": 1
        })
    }
}

/// A static stream name whose non-empty invariant was admitted during const
/// evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaticStreamName {
    value: &'static str,
}

impl StaticStreamName {
    /// Admit a static stream name, returning `None` for the empty string.
    #[must_use]
    pub const fn new(value: &'static str) -> Option<Self> {
        if value.is_empty() {
            None
        } else {
            Some(Self { value })
        }
    }
}

/// The empty string does not name a container stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a source stream name cannot be empty")]
pub struct EmptyStreamName;

impl StreamName {
    /// Construct a stream name from a static proof.
    #[must_use]
    pub const fn from_static(proof: StaticStreamName) -> Self {
        Self(std::borrow::Cow::Borrowed(proof.value))
    }

    /// Returns the stream name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Append a value to an admitted stream-name prefix.
    ///
    /// The prefix proves non-empty output.
    #[must_use]
    pub fn with_suffix(self, suffix: impl fmt::Display) -> Self {
        Self(std::borrow::Cow::Owned(format!("{}{}", self.0, suffix)))
    }
}

/// Build a checked stream name from a literal.
///
/// ```compile_fail
/// # fn main() {
/// let _ = cadmpeg_ir::stream_name!("");
/// # }
/// ```
#[macro_export]
macro_rules! stream_name {
    ($value:literal) => {{
        const STATIC_STREAM_NAME: $crate::StaticStreamName =
            match $crate::StaticStreamName::new($value) {
                Some(name) => name,
                None => panic!("a source stream name cannot be empty"),
            };
        $crate::StreamName::from_static(STATIC_STREAM_NAME)
    }};
}

impl TryFrom<String> for StreamName {
    type Error = EmptyStreamName;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        if name.is_empty() {
            return Err(EmptyStreamName);
        }
        Ok(Self(std::borrow::Cow::Owned(name)))
    }
}

impl From<StreamName> for String {
    fn from(name: StreamName) -> Self {
        name.0.into_owned()
    }
}

/// Owner of retained source bytes. An empty wire spelling names the root stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceOwner {
    /// Bytes in the root source stream.
    Root,
    /// Bytes in a named container stream.
    Named(StreamName),
}

impl SourceOwner {
    #[must_use]
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Root => "",
            Self::Named(stream) => stream.as_str(),
        }
    }
}

impl From<String> for SourceOwner {
    fn from(stream: String) -> Self {
        if stream.is_empty() {
            Self::Root
        } else {
            Self::Named(StreamName(std::borrow::Cow::Owned(stream)))
        }
    }
}

impl From<&str> for SourceOwner {
    fn from(stream: &str) -> Self {
        Self::from(stream.to_owned())
    }
}

impl From<StreamName> for SourceOwner {
    fn from(stream: StreamName) -> Self {
        Self::Named(stream)
    }
}

impl Serialize for SourceOwner {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SourceOwner {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from(String::deserialize(deserializer)?))
    }
}

/// Source format and optional named stream used by a report loss.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    format: String,
    stream: Option<StreamName>,
}

/// Source provenance attached to a report loss.
pub type SourceProvenance = Provenance<SourceLocation>;

/// Opaque owned reference to an annotation stream.
///
/// The admitted name travels with the provenance in memory and on the wire.
/// Moving or merging annotations cannot invalidate the stream reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationLocation {
    stream: Arc<StreamName>,
}

/// Provenance attached to an entity in [`crate::Annotations`].
pub type AnnotationProvenance = Provenance<AnnotationLocation, Option<u64>, AnnotationTag>;

impl Provenance<AnnotationLocation, Option<u64>, AnnotationTag> {
    pub(crate) fn annotation(
        stream: Arc<StreamName>,
        offset: Option<u64>,
        tag: Option<AnnotationTag>,
    ) -> Self {
        Self {
            location: AnnotationLocation { stream },
            offset,
            tag,
        }
    }

    /// Return the owned source stream name.
    #[must_use]
    pub fn stream(&self) -> &str {
        self.location.stream.as_str()
    }

    pub(crate) fn stream_mut(&mut self) -> &mut Arc<StreamName> {
        &mut self.location.stream
    }
}

impl Provenance<SourceLocation> {
    /// Construct provenance relative to a format's root source stream.
    pub fn root(format: impl Into<String>, offset: u64) -> Self {
        Self {
            location: SourceLocation {
                format: format.into(),
                stream: None,
            },
            offset,
            tag: None,
        }
    }

    /// Construct provenance relative to a named container stream.
    pub fn in_stream(format: impl Into<String>, stream: StreamName, offset: u64) -> Self {
        Self {
            location: SourceLocation {
                format: format.into(),
                stream: Some(stream),
            },
            offset,
            tag: None,
        }
    }

    /// Attach a source record or class name.
    #[must_use]
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    /// Attach an optional source record or class name.
    #[must_use]
    pub fn with_optional_tag(mut self, tag: Option<String>) -> Self {
        self.tag = tag;
        self
    }

    /// The named container stream, or `None` for the root stream.
    #[must_use]
    pub const fn source_stream(&self) -> Option<&StreamName> {
        self.location.stream.as_ref()
    }

    pub(crate) fn set_stream(&mut self, stream: StreamName) {
        self.location.stream = Some(stream);
    }
}

/// The source location of an annotated record.
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct AnnotationProvenanceWire {
    /// Container stream that holds the record.
    stream: StreamName,
    /// Byte offset of the record within its source stream, when known.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_offset"
    )]
    offset: Option<u64>,
    /// Source record or class name, when the decoder can attribute one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tag"
    )]
    tag: Option<String>,
}

impl<'de> Deserialize<'de> for Provenance<AnnotationLocation, Option<u64>, AnnotationTag> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = AnnotationProvenanceWire::deserialize(deserializer)?;
        Ok(Self {
            location: AnnotationLocation {
                stream: Arc::new(wire.stream),
            },
            offset: wire.offset,
            tag: wire.tag.map(AnnotationTag::intern_owned),
        })
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for Provenance<AnnotationLocation, Option<u64>, AnnotationTag> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "AnnotationProvenance".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        AnnotationProvenanceWire::json_schema(generator)
    }
}

/// Source provenance attached to a report loss.
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct SourceProvenanceWire {
    /// Source format of the record.
    format: String,
    /// The named container stream. Absent for the root stream.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_stream"
    )]
    stream: Option<StreamName>,
    /// Byte offset of the record within its source stream.
    offset: u64,
    /// Source record or class name, when the decoder can attribute one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tag"
    )]
    tag: Option<String>,
}

impl From<SourceProvenanceWire> for Provenance<SourceLocation> {
    fn from(wire: SourceProvenanceWire) -> Self {
        Self {
            location: SourceLocation {
                format: wire.format,
                stream: wire.stream,
            },
            offset: wire.offset,
            tag: wire.tag,
        }
    }
}

impl<'de> Deserialize<'de> for Provenance<SourceLocation> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        SourceProvenanceWire::deserialize(deserializer).map(Self::from)
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for Provenance<SourceLocation> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "SourceProvenance".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        SourceProvenanceWire::json_schema(generator)
    }
}

/// How an entity or field value was established from its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum Exactness {
    /// Read verbatim from the source stream with no transformation beyond
    /// documented unit conversion.
    ByteExact,
    /// Computed deterministically from byte-exact inputs.
    Derived,
    /// Filled in from context or convention rather than an explicit source field.
    Inferred,
    /// Origin or trustworthiness could not be established.
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::{SourceObjectAssociation, SourceProvenance};
    use crate::test_support::wire;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn a_source_object_names_any_codec_id() {
        for format in ["3dm", "usd", "step"] {
            let wire =
                cadmpeg_core::json!({"format": format, "object_id": "#42", "instance_path": []});
            let value: SourceObjectAssociation =
                json::from_value(wire.clone()).expect("a codec id");
            assert_eq!(value.format.as_str(), format);
            assert_eq!(json::to_value(value).expect("serialize"), wire);
        }
        for format in ["", "Step", "st-ep", "step "] {
            json::from_value::<SourceObjectAssociation>(
                cadmpeg_core::json!({"format": format, "object_id": "#42", "instance_path": []}),
            )
            .expect_err("not a codec id");
        }
    }

    #[test]
    fn a_source_provenance_stream_is_named_or_absent() {
        let root = SourceProvenance::root("iges", 12);
        let wire = json::to_value(&root).expect("serialize");
        assert_eq!(wire, cadmpeg_core::json!({"format": "iges", "offset": 12}));
        let read: SourceProvenance = json::from_value(wire).expect("root reads back");
        assert_eq!(
            wire::field_or_default::<Option<String>>(&read, "stream").as_deref(),
            None
        );
        assert_eq!(read, root);

        let named = SourceProvenance::in_stream("fcstd", crate::stream_name!("Document.xml"), 0);
        let wire = json::to_value(&named).expect("serialize");
        assert_eq!(
            wire,
            cadmpeg_core::json!({"format": "fcstd", "stream": "Document.xml", "offset": 0})
        );
        let read: SourceProvenance = json::from_value(wire).expect("named reads back");
        assert_eq!(
            wire::field_or_default::<Option<String>>(&read, "stream").as_deref(),
            Some("Document.xml")
        );

        let error = json::from_value::<SourceProvenance>(
            cadmpeg_core::json!({"format": "iges", "stream": "", "offset": 0}),
        )
        .expect_err("the empty string does not name a stream")
        .to_string();
        assert!(error.contains("stream name cannot be empty"), "{error}");
    }

    #[test]
    fn source_object_identity_is_nonempty_and_preserves_wire() {
        let wire = cadmpeg_core::json!({"format": "step", "object_id": "#42", "instance_path": []});
        let value: SourceObjectAssociation =
            json::from_value(wire.clone()).expect("nonempty identity");
        assert_eq!(json::to_value(value).expect("serialize"), wire);
        let error = json::from_value::<SourceObjectAssociation>(
            cadmpeg_core::json!({"format": "step", "object_id": "", "instance_path": []}),
        )
        .expect_err("empty identity");
        assert!(error.to_string().contains("object_id"));
    }

    #[test]
    fn source_geometry_role_preserves_ownership_and_requires_omission_for_absence() {
        for role in ["independent", "support"] {
            let wire = cadmpeg_core::json!({
                "format": "iges", "object_id": "D1", "instance_path": [], "geometry_role": role
            });
            let value: SourceObjectAssociation =
                json::from_value(wire.clone()).expect("source ownership");
            assert_eq!(json::to_value(value).expect("serialize"), wire);
        }
        for role in [serde_json::Value::Null, cadmpeg_core::json!("unknown")] {
            let error = json::from_value::<SourceObjectAssociation>(cadmpeg_core::json!({
                "format": "iges", "object_id": "D1", "instance_path": [], "geometry_role": role
            }))
            .expect_err("invalid ownership");
            assert!(error.to_string().contains("geometry_role"));
        }
    }

    #[test]
    fn annotation_tag_intern_roundtrip_and_json_parity() {
        use super::{AnnotationProvenance, AnnotationTag};
        use std::sync::Arc;

        assert_eq!(
            std::mem::size_of::<Option<AnnotationTag>>(),
            std::mem::size_of::<Option<String>>(),
            "Option<AnnotationTag> must stay 24 bytes inline"
        );
        for known in [
            "face",
            "coedge",
            "edge",
            "loop",
            "vertex",
            "point",
            "surface",
            "curve",
            "pcurve",
            "shell",
            "region",
            "body",
            "delta_state",
            "history_stream",
            "persistent_subentity_tag",
        ] {
            let tag = AnnotationTag::intern(known);
            assert!(matches!(tag.0, super::AnnotationTagRepr::Static(_)));
            assert_eq!(tag.as_str(), known);
            assert_eq!(&*tag, known);
            assert_eq!(tag, known);
            let owned = AnnotationTag::from(known.to_owned());
            assert!(matches!(owned.0, super::AnnotationTagRepr::Static(_)));
            assert_eq!(owned, tag);
        }

        let dynamic = AnnotationTag::intern("custom_dynamic_tag_h16c");
        assert!(matches!(dynamic.0, super::AnnotationTagRepr::Owned(_)));
        assert_eq!(dynamic.as_str(), "custom_dynamic_tag_h16c");

        let stream = Arc::new(crate::stream_name!("f3d:Breps.BlobParts/body.smbh"));
        for raw in ["face", "custom_dynamic_tag_h16c"] {
            let prov = AnnotationProvenance::annotation(
                stream.clone(),
                Some(128),
                Some(AnnotationTag::intern(raw)),
            );
            let wire = json::to_value(&prov).expect("serialize");
            assert_eq!(
                wire,
                cadmpeg_core::json!({
                    "stream": "f3d:Breps.BlobParts/body.smbh",
                    "offset": 128,
                    "tag": raw
                })
            );
            let decoded: AnnotationProvenance = json::from_value(wire).expect("deserialize");
            assert_eq!(decoded, prov);
            assert_eq!(decoded.tag.as_deref(), Some(raw));
        }
    }
}

cadmpeg_core::named_optional_field!(
    deserialize_geometry_role,
    SourceGeometryRole,
    "geometry_role"
);
cadmpeg_core::named_optional_field!(deserialize_tag, String, "tag");
cadmpeg_core::named_optional_field!(deserialize_offset, u64, "offset");
cadmpeg_core::named_optional_field!(deserialize_stream, StreamName, "stream");

mod identity_rewrite;

mod serialization;
