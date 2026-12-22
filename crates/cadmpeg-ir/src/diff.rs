// SPDX-License-Identifier: Apache-2.0
//! Structural comparison of IR documents.
//!
//! Numbers compare through [`crate::compare`], so a coordinate that
//! differs only in the last place — what the same file decoded under two
//! platforms' libm produces — is not reported as a change, while an integer
//! count, index, or degree that moved by one always is. That module states the
//! tolerance and its caveats, including that the relation is not transitive:
//! every verdict here concerns exactly the two documents passed in.
//!
//! The comparison covers fragment, tolerances, up axis, scope, omitted products, every geometry,
//! model, design, process, and native arena, and
//! [`crate::document::SourceMeta`] — the source format id, all dialect layers,
//! and its attributes, where a codec records the program version, the object
//! count, and the rest of what it read out of the container.
//!
//! A document with no `source` compares with an absent format, dialect set, and
//! attribute map. Two documents that both lack source metadata therefore agree,
//! and a document that gained populated source metadata differs.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Deref;

use crate::compare::{floats_agree, values_agree};
use crate::document::ArenaName;
use cadmpeg_core::decode::{ContentScope, Omissions};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::NonBlankString;

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::ser::SerializeTuple;
use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::CadIr;

/// One differing source attribute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct AttributeChange {
    /// Attribute key.
    pub key: NonBlankString,
    /// Value in the left-hand document, absent when only the right-hand document
    /// carries the key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<String>,
    /// Value in the right-hand document, absent when only the left-hand document
    /// carries the key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<String>,
}

/// Changes in the two documents' source metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[non_exhaustive]
pub struct SourceDiff {
    /// `(left, right)` source format ids, present only when they differ.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<(String, String)>"))]
    pub format_change: Option<FormatChange>,
    /// `(left, right)` complete dialect-layer sets, present when they differ.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<(Option<DialectLayers>, Option<DialectLayers>)>")
    )]
    pub dialects_change: Option<DialectsChange>,
    /// Differing attributes, each a difference.
    pub attributes: Vec<AttributeChange>,
}

/// A change between two source formats, with absence represented explicitly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatChange {
    before: Option<String>,
    after: Option<String>,
}

impl FormatChange {
    fn between(before: Option<&str>, after: Option<&str>) -> Option<Self> {
        (before != after).then(|| Self {
            before: before.map(str::to_owned),
            after: after.map(str::to_owned),
        })
    }

    /// Returns the left-hand source format, or `None` when it was absent.
    #[must_use]
    pub fn before(&self) -> Option<&str> {
        self.before.as_deref()
    }

    /// Returns the right-hand source format, or `None` when it is absent.
    #[must_use]
    pub fn after(&self) -> Option<&str> {
        self.after.as_deref()
    }
}

impl Serialize for FormatChange {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(2)?;
        tuple.serialize_element(self.before().unwrap_or(""))?;
        tuple.serialize_element(self.after().unwrap_or(""))?;
        tuple.end()
    }
}

/// A change between two complete dialect-layer sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialectsChange {
    before: Option<DialectLayers>,
    after: Option<DialectLayers>,
}

impl DialectsChange {
    fn between(before: Option<&DialectLayers>, after: Option<&DialectLayers>) -> Option<Self> {
        (before != after).then(|| Self {
            before: before.cloned(),
            after: after.cloned(),
        })
    }

    /// Returns the left-hand dialect layers, or `None` when they were absent.
    #[must_use]
    pub fn before(&self) -> Option<&DialectLayers> {
        self.before.as_ref()
    }

    /// Returns the right-hand dialect layers, or `None` when they are absent.
    #[must_use]
    pub fn after(&self) -> Option<&DialectLayers> {
        self.after.as_ref()
    }
}

impl Serialize for DialectsChange {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(2)?;
        tuple.serialize_element(&self.before)?;
        tuple.serialize_element(&self.after)?;
        tuple.end()
    }
}

impl SourceDiff {
    /// Returns `true` when nothing that counts as a difference changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.format_change.is_none() && self.dialects_change.is_none() && self.attributes.is_empty()
    }
}

/// A non-empty list of top-level entity field names that differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct NonEmptyFields(Vec<String>);

impl NonEmptyFields {
    /// Construct a field list, rejecting the empty list.
    #[must_use]
    pub fn new(fields: Vec<String>) -> Option<Self> {
        (!fields.is_empty()).then_some(Self(fields))
    }
}

impl Deref for NonEmptyFields {
    type Target = [String];

    fn deref(&self) -> &[String] {
        &self.0
    }
}

impl<U> PartialEq<[U]> for NonEmptyFields
where
    String: PartialEq<U>,
{
    fn eq(&self, other: &[U]) -> bool {
        self.0.as_slice() == other
    }
}

impl<U, const N: usize> PartialEq<[U; N]> for NonEmptyFields
where
    String: PartialEq<U>,
{
    fn eq(&self, other: &[U; N]) -> bool {
        self.0.as_slice() == other.as_slice()
    }
}

/// A modified entity and its differing top-level fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[non_exhaustive]
pub struct ModifiedEntity {
    /// Diff key of the entity, as produced by the arena's key function.
    pub id: String,
    /// Names of the top-level entity fields whose JSON-serialized values differ
    /// between the two documents.
    pub fields: NonEmptyFields,
}

/// Compared arena: a registered arena, the design's name table, or a native
/// namespace arena.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ArenaKind {
    /// An arena declared by `arena_registry!`.
    Registered(ArenaName),
    /// The name table of the design, serialized as `design.names`, keyed by
    /// entity id.
    DesignNames,
    /// A native namespace arena, serialized as `native.{format}.{name}`.
    Native {
        /// Source-format namespace.
        format: String,
        /// Arena name inside that namespace.
        name: String,
    },
}

const DESIGN_NAMES: &str = "design.names";

impl ArenaKind {
    /// Native namespace arena named `native.{format}.{name}` on the wire.
    #[must_use]
    pub fn native(format: impl Into<String>, name: impl Into<String>) -> Self {
        Self::Native {
            format: format.into(),
            name: name.into(),
        }
    }
}

impl fmt::Display for ArenaKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Registered(name) => f.write_str(name.as_str()),
            Self::DesignNames => f.write_str(DESIGN_NAMES),
            Self::Native { format, name } => write!(f, "native.{format}.{name}"),
        }
    }
}

impl PartialEq<str> for ArenaKind {
    fn eq(&self, other: &str) -> bool {
        match self {
            Self::Registered(name) => name.as_str() == other,
            Self::DesignNames => other == DESIGN_NAMES,
            Self::Native { format, name } => {
                other
                    .strip_prefix("native.")
                    .and_then(|rest| rest.split_once('.'))
                    == Some((format.as_str(), name.as_str()))
            }
        }
    }
}

impl PartialEq<&str> for ArenaKind {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

impl Serialize for ArenaKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for ArenaKind {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ArenaKind".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        String::json_schema(generator)
    }
}

/// Changes within one entity arena.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[non_exhaustive]
pub struct ArenaDiff {
    /// Arena name; design and process arenas use their home and field name.
    pub kind: ArenaKind,
    /// Diff keys of entities present only in the right-hand document.
    pub added: Vec<String>,
    /// Diff keys of entities present only in the left-hand document.
    pub removed: Vec<String>,
    /// Entities present in both documents with at least one differing field.
    pub modified: Vec<ModifiedEntity>,
}

/// Structural changes between two IR documents.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct IrDiff {
    /// `(left, right)` tolerances, present only when the two documents' tolerances differ.
    pub tolerance_change: Option<(crate::units::Tolerances, crate::units::Tolerances)>,
    /// `(left, right)` up axes, present only when the two documents' up axes differ.
    pub up_axis_change: Option<(
        Option<crate::up_axis::UpAxis>,
        Option<crate::up_axis::UpAxis>,
    )>,
    /// `(left, right)` scopes, present only when the two documents hold
    /// different classes.
    pub scope_change: Option<(ContentScope, ContentScope)>,
    /// The two sets of omitted products, present when they differ.
    pub omitted_change: Option<(Omissions, Omissions)>,
    /// `(left, right)` fragment flags, present when they differ.
    pub fragment_change: Option<(bool, bool)>,
    /// Source-metadata changes, including the informational digest section.
    pub source: SourceDiff,
    /// Per-arena diffs, one entry per arena compared.
    pub per_arena: Vec<ArenaDiff>,
}

impl IrDiff {
    /// Returns `true` when neither fragment, tolerances, up axis, scope, omissions, source metadata, nor
    /// any arena differ.
    pub fn is_empty(&self) -> bool {
        self.tolerance_change.is_none()
            && self.up_axis_change.is_none()
            && self.scope_change.is_none()
            && self.omitted_change.is_none()
            && self.fragment_change.is_none()
            && self.source.is_empty()
            && self.per_arena.iter().all(|arena| {
                arena.added.is_empty() && arena.removed.is_empty() && arena.modified.is_empty()
            })
    }
}

#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "IrDiff"))]
struct IrDiffWriteWire<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    unit_change: Option<(
        crate::units::CanonicalUnitsWire,
        crate::units::CanonicalUnitsWire,
    )>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tolerance_change: &'a Option<(crate::units::Tolerances, crate::units::Tolerances)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    up_axis_change: &'a Option<(
        Option<crate::up_axis::UpAxis>,
        Option<crate::up_axis::UpAxis>,
    )>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope_change: &'a Option<(ContentScope, ContentScope)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(
            with = "Option<(Vec<cadmpeg_core::decode::Omitted>, Vec<cadmpeg_core::decode::Omitted>)>"
        )
    )]
    omitted_change: &'a Option<(Omissions, Omissions)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fragment_change: &'a Option<(bool, bool)>,
    source: &'a SourceDiff,
    per_arena: &'a [ArenaDiff],
}

impl Serialize for IrDiff {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        IrDiffWriteWire {
            unit_change: None,
            tolerance_change: &self.tolerance_change,
            up_axis_change: &self.up_axis_change,
            scope_change: &self.scope_change,
            omitted_change: &self.omitted_change,
            fragment_change: &self.fragment_change,
            source: &self.source,
            per_arena: &self.per_arena,
        }
        .serialize(serializer)
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for IrDiff {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "IrDiff".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        IrDiffWriteWire::json_schema(generator)
    }
}

/// Top-level field names whose values do not agree, tolerating last-place
/// disagreement in fractional numbers at any depth beneath a field.
///
/// A field present on one side and absent on the other always counts as
/// differing, so an `Option` that gained or lost a value is reported even when
/// the value would have agreed. The caller has found the two entities unequal,
/// so when their JSON values are identical the difference is one JSON does not
/// state, and the whole value is reported.
fn differing_fields<T: Serialize>(left: &T, right: &T) -> Vec<String> {
    let (Ok(Value::Object(left)), Ok(Value::Object(right))) = (
        crate::hash::finite_json::to_json_value(left),
        crate::hash::finite_json::to_json_value(right),
    ) else {
        return vec!["value".to_string()];
    };
    if left == right {
        return vec!["value".to_string()];
    }
    left.keys()
        .chain(right.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|key| match (left.get(*key), right.get(*key)) {
            (Some(before), Some(after)) => values_agree(before, after).is_err(),
            (None, None) => false,
            _ => true,
        })
        .cloned()
        .collect()
}

fn arena<T, F>(kind: ArenaKind, left: &[T], right: &[T], identity: F) -> ArenaDiff
where
    T: PartialEq + Serialize,
    F: for<'a> Fn(&'a T) -> &'a str,
{
    let left: BTreeMap<_, _> = left
        .iter()
        .map(|entity| (identity(entity), entity))
        .collect();
    let right: BTreeMap<_, _> = right
        .iter()
        .map(|entity| (identity(entity), entity))
        .collect();
    let removed = left
        .keys()
        .filter(|id| !right.contains_key(*id))
        .map(|id| (*id).to_owned())
        .collect();
    let added = right
        .keys()
        .filter(|id| !left.contains_key(*id))
        .map(|id| (*id).to_owned())
        .collect();
    let modified = left
        .iter()
        .filter_map(|(id, before)| {
            let after = right.get(id)?;
            // Empty differing_fields means every difference JSON states was
            // below tolerance.
            if *before == *after {
                return None;
            }
            let fields = NonEmptyFields::new(differing_fields(*before, *after))?;
            Some(ModifiedEntity {
                id: (*id).to_owned(),
                fields,
            })
        })
        .collect();
    ArenaDiff {
        kind,
        added,
        removed,
        modified,
    }
}

macro_rules! define_diff_arenas {
    ($( $field:ident: $element:ty, $class:ident, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; )*) => {
        fn diff_arenas(left: &CadIr, right: &CadIr) -> Vec<ArenaDiff> {
            vec![$(arena(
                ArenaKind::Registered(crate::document::arena_name!($field, $class, $home)),
                &left.$home.$field,
                &right.$home.$field,
                crate::schema::ArenaRecord::record_identity,
            )),*]
        }
    };
}
crate::document::classified_arena_registry!(define_diff_arenas);

/// One entry of the design's name table, compared as a record keyed by its
/// entity's id.
#[derive(PartialEq, Serialize)]
struct NameRow<'a> {
    entity: &'a crate::design::refs::EntityRef,
    entry: &'a crate::design::names::NameEntry,
}

fn name_rows(ir: &CadIr) -> Vec<NameRow<'_>> {
    ir.design
        .names
        .entries()
        .iter()
        .map(|(entity, entry)| NameRow { entity, entry })
        .collect()
}

fn diff_names(left: &CadIr, right: &CadIr) -> ArenaDiff {
    let rows = name_rows;
    arena(
        ArenaKind::DesignNames,
        &rows(left),
        &rows(right),
        |row: &NameRow<'_>| row.entity.id(),
    )
}

fn diff_native_namespaces(left: &CadIr, right: &CadIr) -> Vec<ArenaDiff> {
    let namespaces = left
        .native
        .0
        .keys()
        .chain(right.native.0.keys())
        .collect::<std::collections::BTreeSet<_>>();
    namespaces
        .into_iter()
        .flat_map(|namespace| {
            let left_ns = left.native.namespace_any(namespace.as_str());
            let right_ns = right.native.namespace_any(namespace.as_str());
            let arenas = left_ns
                .into_iter()
                .flat_map(|value| value.arenas().keys())
                .chain(right_ns.into_iter().flat_map(|value| value.arenas().keys()))
                .collect::<std::collections::BTreeSet<_>>();
            arenas.into_iter().map(move |name| {
                arena(
                    ArenaKind::native(namespace.as_str(), name.as_str()),
                    left_ns
                        .and_then(|value| value.arenas().get(name))
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                    right_ns
                        .and_then(|value| value.arenas().get(name))
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                    |record| record.id(),
                )
            })
        })
        .collect()
}

/// Whether two tolerance declarations agree, each component within the
/// comparator's tolerance.
fn tolerances_agree(left: crate::units::Tolerances, right: crate::units::Tolerances) -> bool {
    floats_agree(left.linear.get(), right.linear.get())
        && floats_agree(left.angular.get(), right.angular.get())
}

/// Compare the source metadata of two documents, classifying each differing
/// attribute as a difference or as an informational machine-local digest.
fn diff_source(left: &CadIr, right: &CadIr) -> SourceDiff {
    let empty_attributes = BTreeMap::new();
    let left_format = left
        .source
        .as_ref()
        .map(crate::document::SourceMeta::format);
    let right_format = right
        .source
        .as_ref()
        .map(crate::document::SourceMeta::format);
    let left_dialects = left.source.as_ref().and_then(|source| source.dialects());
    let right_dialects = right.source.as_ref().and_then(|source| source.dialects());
    let left_attributes = left
        .source
        .as_ref()
        .map_or(&empty_attributes, |source| &source.attributes);
    let right_attributes = right
        .source
        .as_ref()
        .map_or(&empty_attributes, |source| &source.attributes);
    let mut result = SourceDiff {
        format_change: FormatChange::between(left_format, right_format),
        dialects_change: DialectsChange::between(left_dialects, right_dialects),
        ..SourceDiff::default()
    };
    result.attributes = attribute_changes(left_attributes, right_attributes);
    result
}

/// Compare two string maps by key, reporting one change per differing key in
/// key order.
fn attribute_changes(
    left: &BTreeMap<NonBlankString, String>,
    right: &BTreeMap<NonBlankString, String>,
) -> Vec<AttributeChange> {
    left.keys()
        .chain(right.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|key| {
            let before = left.get(key);
            let after = right.get(key);
            (before != after).then(|| AttributeChange {
                key: key.clone(),
                left: before.cloned(),
                right: after.cloned(),
            })
        })
        .collect()
}

/// Compare tolerances, source metadata, and every entity arena by stable
/// entity ID.
///
/// Fractional numbers compare within the tolerance stated by
/// [`crate::compare`]; integers, strings, enums, and structure
/// compare exactly. Source attributes are strings and compare exactly; a
/// machine-local digest among them is reported without counting as a difference.
pub fn diff(left: &CadIr, right: &CadIr) -> IrDiff {
    let tolerance_change = (!tolerances_agree(left.tolerances, right.tolerances))
        .then_some((left.tolerances, right.tolerances));
    let up_axis_change = (left.up_axis != right.up_axis).then_some((left.up_axis, right.up_axis));
    let scope_change = (left.scope() != right.scope()).then_some((left.scope(), right.scope()));
    let mut per_arena = diff_arenas(left, right);
    per_arena.push(diff_names(left, right));
    per_arena.extend(diff_native_namespaces(left, right));
    IrDiff {
        tolerance_change,
        up_axis_change,
        scope_change,
        omitted_change: (left.omitted() != right.omitted())
            .then(|| (left.omitted().clone(), right.omitted().clone())),
        fragment_change: (left.fragment != right.fragment)
            .then_some((left.fragment, right.fragment)),
        source: diff_source(left, right),
        per_arena,
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;
    use std::collections::BTreeMap;

    use super::diff;
    use crate::examples::unit_cube;

    #[test]
    fn an_omitted_product_differs_from_an_empty_product() {
        let full = crate::CadIr::empty();
        let mut partial = full.clone();
        partial
            .omitted_mut()
            .insert(cadmpeg_core::decode::Product::ModelingHistory);
        let change = diff(&full, &partial);
        assert!(!change.is_empty());
        assert_eq!(
            json::to_value(&change).unwrap()["omitted_change"],
            cadmpeg_core::json!([[], ["modeling_history"]])
        );
        let same = diff(&partial, &partial);
        assert!(same.is_empty());
        assert!(json::to_value(&same)
            .unwrap()
            .get("omitted_change")
            .is_none());
    }

    #[test]
    fn detects_changes_in_all_document_dimensions() {
        let left = unit_cube().expect("valid unit cube fixture");
        let mut right = left.clone();
        let moved = right.geometry.points[0].position().get();
        right.geometry.points[0].set_position(
            crate::units::FinitePoint3::new(crate::math::Point3::new(
                moved.x + 1.0,
                moved.y,
                moved.z,
            ))
            .expect("a finite position is a point"),
        );
        right.geometry.loops.pop();
        right.geometry.coedges.pop();

        let result = diff(&left, &right);
        assert!(!result.is_empty());
        assert_eq!(
            result
                .per_arena
                .iter()
                .find(|a| a.kind == "points")
                .expect("required invariant")
                .modified[0]
                .fields,
            ["position"]
        );
        assert_eq!(
            result
                .per_arena
                .iter()
                .find(|a| a.kind == "loops")
                .expect("required invariant")
                .removed
                .len(),
            1
        );
        assert_eq!(
            result
                .per_arena
                .iter()
                .find(|a| a.kind == "coedges")
                .expect("required invariant")
                .removed
                .len(),
            1
        );
    }

    /// Modified entity IDs in one arena of a diff.
    fn modified(result: &super::IrDiff, kind: &str) -> Vec<String> {
        result
            .per_arena
            .iter()
            .find(|arena| arena.kind == *kind)
            .expect("every model arena appears in every diff")
            .modified
            .iter()
            .map(|entity| entity.id.clone())
            .collect()
    }

    /// Index of a point whose `x` is at unit magnitude or above.
    fn scaled_point(ir: &crate::CadIr) -> usize {
        ir.geometry
            .points
            .iter()
            .position(|point| point.position().get().x.abs() >= 1.0)
            .expect("the cube fixture places points away from the origin")
    }

    /// A coordinate moved by one unit in the last place, which is what the same
    /// file decoded under two platforms' libm produces.
    #[test]
    fn a_last_place_coordinate_move_is_not_a_difference() {
        let left = unit_cube().expect("valid unit cube fixture");
        let mut right = left.clone();
        let index = scaled_point(&left);
        let before = right.geometry.points[index].position().get().x;
        let after = f64::from_bits(before.to_bits() + 1);
        assert_ne!(
            before.to_bits(),
            after.to_bits(),
            "the coordinate must move, or this test proves nothing"
        );
        let moved = right.geometry.points[index].position().get();
        right.geometry.points[index].set_position(
            crate::units::FinitePoint3::new(crate::math::Point3::new(after, moved.y, moved.z))
                .expect("a finite position is a point"),
        );

        assert_ne!(
            json::to_value(&left.geometry.points).expect("test fixture invariant"),
            json::to_value(&right.geometry.points).expect("test fixture invariant"),
            "the serialized documents must differ, or exact equality would pass too"
        );
        let result = diff(&left, &right);
        assert!(result.is_empty(), "{result:?}");
    }

    /// A tolerance declaration moved in the last place is the same declaration.
    #[test]
    fn a_last_place_tolerance_move_is_not_a_difference() {
        let left = unit_cube().expect("valid unit cube fixture");
        let mut right = left.clone();
        right.tolerances.linear = crate::scalar::PositiveLength::new(f64::from_bits(
            left.tolerances.linear.get().to_bits() + 1,
        ))
        .expect("positive finite tolerance");
        assert!(diff(&left, &right).is_empty());

        right.tolerances.linear =
            crate::scalar::PositiveLength::new(left.tolerances.linear.get() * 2.0)
                .expect("positive finite tolerance");
        assert!(diff(&left, &right).tolerance_change.is_some());
    }

    /// A changed or newly stated up axis is a difference.
    #[test]
    fn an_up_axis_change_is_reported() {
        use crate::up_axis::UpAxis;
        let left = unit_cube().expect("valid unit cube fixture");
        let mut right = left.clone();
        assert!(diff(&left, &right).up_axis_change.is_none());
        right.up_axis = Some(UpAxis::Y);
        let result = diff(&left, &right);
        assert_eq!(result.up_axis_change, Some((None, Some(UpAxis::Y))));
        assert!(!result.is_empty());
        let mut z = left.clone();
        z.up_axis = Some(UpAxis::Z);
        assert_eq!(
            diff(&z, &right).up_axis_change,
            Some((Some(UpAxis::Z), Some(UpAxis::Y)))
        );
    }

    /// Two documents that hold different classes differ, and the diff
    /// states both scopes.
    #[test]
    fn a_scope_change_is_a_difference() {
        use cadmpeg_core::decode::ContentScope;

        let left = unit_cube().expect("valid unit cube fixture");
        let mut right = left.clone();
        right.set_scope(ContentScope::geometry());
        let result = diff(&left, &right);
        assert_eq!(
            result.scope_change,
            Some((ContentScope::full(), ContentScope::geometry()))
        );
        assert!(!result.is_empty());
        assert_eq!(
            cadmpeg_core::serde_erase::json::to_value(&result).expect("diff serializes")
                ["scope_change"],
            cadmpeg_core::json!([
                {"model": true, "design": true, "process": true},
                {"model": true, "design": false, "process": false}
            ])
        );
        assert!(diff(&left, &left).scope_change.is_none());
    }

    #[test]
    fn fragment_change_is_a_difference() {
        let left = unit_cube().expect("valid unit cube fixture");
        let mut right = left.clone();
        right.fragment = !left.fragment;
        let result = diff(&left, &right);
        assert_eq!(
            result.fragment_change,
            Some((left.fragment, right.fragment))
        );
        assert!(!result.is_empty());
        assert_eq!(
            json::to_value(&result).expect("diff serializes")["fragment_change"],
            cadmpeg_core::json!([left.fragment, right.fragment])
        );
        assert!(diff(&left, &left).is_empty());
    }

    /// A change with physical meaning stays reported. A relative `1.0e-6` on a
    /// coordinate is six orders above the tolerance.
    #[test]
    fn a_genuine_coordinate_change_is_still_reported() {
        let left = unit_cube().expect("valid unit cube fixture");
        let mut right = left.clone();
        let index = scaled_point(&left);
        let point = right.geometry.points[index].position().get();
        right.geometry.points[index].set_position(
            crate::units::FinitePoint3::new(crate::math::Point3::new(
                point.x.mul_add(1.0e-6, point.x),
                point.y,
                point.z,
            ))
            .expect("a finite position is a point"),
        );

        let result = diff(&left, &right);
        assert!(!result.is_empty());
        assert_eq!(
            modified(&result, "points"),
            [left.geometry.points[index].id.as_str().to_owned()]
        );
    }

    /// An integer field is never tolerated, however large its magnitude and
    /// however small the change relative to it.
    #[test]
    fn an_integer_field_differing_by_one_is_always_reported() {
        use crate::geometry::{nurbs::NurbsCurve, Curve, CurveGeometry, SolvedCurveGeometry};
        use crate::ids::CurveId;
        use crate::math::Point3;

        let nurbs = |degree: u32| Curve {
            parameter_range: None,
            id: CurveId::mint("synthetic:tolerance:curve#nurbs").expect("valid identity"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    degree,
                    if degree == 1 {
                        vec![0.0, 0.0, 0.5, 1.0, 1.0]
                    } else {
                        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
                    },
                    vec![
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(1.0, 0.0, 0.0),
                        Point3::new(2.0, 0.0, 0.0),
                    ],
                    None,
                    false,
                )
                .expect("test fixture invariant"),
            )),
            source_object: None,
        };

        let mut left = unit_cube().expect("valid unit cube fixture");
        let mut right = left.clone();
        left.geometry.curves.push(nurbs(1));
        right.geometry.curves.push(nurbs(2));

        let result = diff(&left, &right);
        assert!(!result.is_empty());
        assert_eq!(
            modified(&result, "curves"),
            ["synthetic:tolerance:curve#nurbs"]
        );
    }

    /// `NaN` and infinity both serialize as `null`, so the JSON projection of
    /// these entities is identical although the entities differ.
    #[test]
    fn a_difference_json_cannot_state_is_reported_modified() {
        #[derive(PartialEq, serde::Serialize)]
        struct Entity {
            id: &'static str,
            value: f64,
        }

        let left = [Entity {
            id: "test:entity#0",
            value: f64::NAN,
        }];
        let right = [Entity {
            id: "test:entity#0",
            value: f64::INFINITY,
        }];
        let result = super::arena(
            super::ArenaKind::native("test", "entities"),
            &left,
            &right,
            |entity| entity.id,
        );
        assert_eq!(
            result
                .modified
                .iter()
                .map(|entity| entity.id.as_str())
                .collect::<Vec<_>>(),
            ["test:entity#0"]
        );
        assert_eq!(result.modified[0].fields, ["value"]);
    }

    /// A cube carrying source metadata with the given attributes.
    fn with_source(attributes: &[(&str, &str)]) -> crate::CadIr {
        let mut ir = unit_cube().expect("valid unit cube fixture");
        ir.source = Some(crate::document::SourceMeta::classified(
            cadmpeg_core::dialect::DialectLayers::of(
                cadmpeg_core::dialect::DialectMatch::admitted(cadmpeg_core::dialect_id!(
                    "rhino:archive-80"
                )),
            ),
            cadmpeg_core::text::named_entries(
                "the fixture document",
                attributes
                    .iter()
                    .map(|(key, value)| ((*key).to_owned(), (*value).to_owned())),
            )
            .expect("the fixture states named attributes"),
        ));
        ir
    }

    fn classify_source(ir: &mut crate::CadIr, dialect: cadmpeg_core::dialect::DialectMatch) {
        let source = ir
            .source
            .take()
            .expect("the test document has source metadata");
        ir.source = Some(crate::document::SourceMeta::classified(
            cadmpeg_core::dialect::DialectLayers::of(dialect),
            source.attributes,
        ));
    }

    #[test]
    fn a_source_attribute_difference_is_a_difference() {
        let left = with_source(&[("program_version", "1.0"), ("object_count", "3")]);
        let right = with_source(&[("program_version", "1.1"), ("object_count", "3")]);

        let result = diff(&left, &right);
        assert!(!result.is_empty());
        assert_eq!(
            result.source.attributes,
            [super::AttributeChange {
                key: cadmpeg_core::nonblank_literal!("program_version"),
                left: Some("1.0".to_owned()),
                right: Some("1.1".to_owned()),
            }]
        );
    }

    /// An attribute present on one side only is a difference in either direction.
    #[test]
    fn an_added_or_removed_source_attribute_is_a_difference() {
        let left = with_source(&[("object_count", "3")]);
        let right = with_source(&[]);

        let forward = diff(&left, &right);
        assert!(!forward.is_empty());
        assert_eq!(forward.source.attributes[0].left.as_deref(), Some("3"));
        assert_eq!(forward.source.attributes[0].right, None);

        let backward = diff(&right, &left);
        assert!(!backward.is_empty());
        assert_eq!(backward.source.attributes[0].left, None);
        assert_eq!(backward.source.attributes[0].right.as_deref(), Some("3"));
    }

    /// A document with no source metadata compares against one that has some
    /// without panicking in either order.
    #[test]
    fn absent_source_metadata_compares_without_panicking() {
        let mut bare = unit_cube().expect("valid unit cube fixture");
        bare.source = None;
        let populated = with_source(&[("object_count", "3")]);

        for (left, right) in [(&bare, &populated), (&populated, &bare)] {
            let result = diff(left, right);
            assert!(!result.is_empty());
            let change = result
                .source
                .format_change
                .as_ref()
                .expect("test fixture invariant");
            assert_ne!(change.before(), change.after());
            assert_eq!(result.source.attributes.len(), 1);
        }

        let rendered =
            json::to_value(&diff(&bare, &populated).source).expect("test fixture invariant");
        assert_eq!(
            rendered["format_change"],
            cadmpeg_core::json!(["", "rhino"])
        );

        assert!(diff(&bare, &bare).is_empty());
    }

    #[test]
    fn identical_documents_have_empty_diff() {
        let ir = unit_cube().expect("valid unit cube fixture");
        assert!(diff(&ir, &ir).is_empty());
    }

    /// The dialect and its declared fields are compared, so a divergence there
    /// cannot pass as agreement.
    #[test]
    fn a_dialect_or_declared_divergence_is_a_difference() {
        let mut left = with_source(&[]);
        let mut right = left.clone();
        classify_source(
            &mut left,
            cadmpeg_core::dialect::DialectMatch::admitted(cadmpeg_core::dialect_id!(
                "rhino:archive-70"
            )),
        );
        classify_source(
            &mut right,
            cadmpeg_core::dialect::DialectMatch::admitted(cadmpeg_core::dialect_id!(
                "rhino:archive-80"
            )),
        );

        let result = diff(&left, &right);
        assert!(!result.is_empty());
        let change = result
            .source
            .dialects_change
            .as_ref()
            .expect("test fixture invariant");
        assert_eq!(
            change.before(),
            left.source
                .as_ref()
                .expect("test fixture invariant")
                .dialects()
        );
        assert_eq!(
            change.after(),
            right
                .source
                .as_ref()
                .expect("test fixture invariant")
                .dialects()
        );

        let mut declared_left = with_source(&[]);
        let mut declared_right = declared_left.clone();
        classify_source(
            &mut declared_left,
            cadmpeg_core::dialect::DialectMatch::admitted(cadmpeg_core::dialect_id!(
                "rhino:archive-70"
            ))
            .with_declared(BTreeMap::from([(
                cadmpeg_core::nonblank_literal!("archive_version"),
                "70".into(),
            )])),
        );
        classify_source(
            &mut declared_right,
            cadmpeg_core::dialect::DialectMatch::admitted(cadmpeg_core::dialect_id!(
                "rhino:archive-70"
            ))
            .with_declared(BTreeMap::from([(
                cadmpeg_core::nonblank_literal!("archive_version"),
                "80".into(),
            )])),
        );

        let declared = diff(&declared_left, &declared_right);
        assert!(!declared.is_empty());
        let declared_change = declared
            .source
            .dialects_change
            .as_ref()
            .expect("test fixture invariant");
        assert_eq!(
            declared_change.before(),
            declared_left
                .source
                .as_ref()
                .expect("test fixture invariant")
                .dialects()
        );
        assert_eq!(
            declared_change.after(),
            declared_right
                .source
                .as_ref()
                .expect("test fixture invariant")
                .dialects()
        );
        assert!(declared.source.attributes.is_empty());
    }

    #[test]
    fn admission_and_instance_divergence_are_differences() {
        use cadmpeg_core::dialect::{DialectLayers, DialectMatch};

        let mut left = with_source(&[]);
        let mut right = left.clone();
        classify_source(
            &mut left,
            DialectMatch::admitted(cadmpeg_core::dialect_id!("rhino:archive-80")),
        );
        classify_source(
            &mut right,
            DialectMatch::refused(cadmpeg_core::dialect_id!("rhino:archive-80")),
        );
        assert!(!diff(&left, &right).is_empty());

        classify_source(
            &mut right,
            DialectMatch::admitted(cadmpeg_core::dialect_id!("rhino:archive-80"))
                .with_instance("embedded/model.3dm"),
        );
        assert!(!diff(&left, &right).is_empty());

        let source = right.source.take().expect("test fixture invariant");
        right.source = Some(crate::document::SourceMeta::classified(
            DialectLayers::of(DialectMatch::admitted(cadmpeg_core::dialect_id!(
                "rhino:archive-80",
            )))
            .with(
                DialectMatch::residual(cadmpeg_core::dialect_id!("acis:text-acis"))
                    .with_instance("body.sat"),
            )
            .expect("the test dialect layers have distinct keys"),
            source.attributes,
        ));
        let result = diff(&left, &right);
        assert!(!result.is_empty());
        assert_eq!(
            result
                .source
                .dialects_change
                .as_ref()
                .expect("test fixture invariant")
                .after()
                .expect("test fixture invariant")
                .iter()
                .count(),
            2
        );
    }

    /// The staged fields add nothing to the serialized diff while they are
    /// empty, which is what keeps this output stable across the migration.
    #[test]
    fn an_unpopulated_dialect_adds_no_key_to_the_serialized_diff() {
        let ir = with_source(&[]);
        let rendered = json::to_string(&diff(&ir, &ir).source).expect("test fixture invariant");

        assert!(!rendered.contains("dialects_change"), "{rendered}");
    }
}
