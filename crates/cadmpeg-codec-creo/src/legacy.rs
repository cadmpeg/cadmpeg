// SPDX-License-Identifier: Apache-2.0
//! Structural grammar for legacy ASCII persistence records.

use cadmpeg_core::decode::{extend_unique, unique_index};
use cadmpeg_core::text::is_decimal_digits;
use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::CodecError;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::num::NonZeroUsize;
use std::ops::Range;

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

pub(crate) mod canonical;
pub(crate) mod compressed;
mod numeric_array;
pub(crate) mod type_code;
use type_code::LegacyTypeCode;

/// The scalar of the one row `name` under `parent`.
fn unique_scalar<'a, K, T>(rows: &'a [ValueRecord<K>], parent: usize, name: &str) -> Option<&'a T>
where
    K: LegacyCode<Payload = NumericPayload<T>>,
{
    let mut matches = rows
        .iter()
        .filter(|record| record.parent == Some(parent) && record.name == name);
    let record = matches.next()?;
    matches.next().is_none().then_some(())?;
    record.payload.scalar()
}

/// Values by parent object and name; `None` marks a name that one parent
/// repeats.
pub(crate) type ValueIndex<'a, K> = HashMap<(usize, &'a str), Option<&'a ValueRecord<K>>>;

pub(crate) fn value_index<'a, K: LegacyCode>(
    records: impl IntoIterator<Item = &'a ValueRecord<K>>,
) -> ValueIndex<'a, K> {
    unique_index(
        records
            .into_iter()
            .filter_map(|record| Some(((record.parent?, record.name.as_str()), record))),
    )
}

/// Objects of one persistence graph by offset and by parent and name.
pub(crate) struct ObjectTree<'a> {
    by_offset: HashMap<usize, Option<&'a ObjectRecord>>,
    children: BTreeMap<(Option<usize>, &'a str), Vec<&'a ObjectRecord>>,
}

impl<'a> ObjectTree<'a> {
    /// Indexes `objects`. An offset that two objects share names neither.
    pub(crate) fn new(objects: impl IntoIterator<Item = &'a ObjectRecord>) -> Self {
        let mut by_offset = HashMap::new();
        let mut children = BTreeMap::<_, Vec<_>>::new();
        for object in objects {
            extend_unique(&mut by_offset, [(object.offset, object)]);
            children
                .entry((object.parent, object.name.as_str()))
                .or_default()
                .push(object);
        }
        Self {
            by_offset,
            children,
        }
    }

    pub(crate) fn has_shared_offset(&self) -> bool {
        self.by_offset.values().any(Option::is_none)
    }

    pub(crate) fn object(&self, offset: usize) -> Option<&'a ObjectRecord> {
        self.by_offset.get(&offset).copied().flatten()
    }

    /// The objects `name` under `parent`; roots have no parent.
    pub(crate) fn children<'s>(
        &'s self,
        parent: Option<usize>,
        name: &'s str,
    ) -> &'s [&'a ObjectRecord] {
        self.children
            .get(&(parent, name))
            .map_or(&[], Vec::as_slice)
    }

    /// The one object `name` under `parent`.
    pub(crate) fn child(&self, parent: Option<usize>, name: &str) -> Option<&'a ObjectRecord> {
        match self.children(parent, name) {
            [child] => Some(child),
            _ => None,
        }
    }

    /// The one child of `parent` whose name starts with `prefix`.
    pub(crate) fn child_with_prefix(
        &self,
        parent: usize,
        prefix: &str,
    ) -> Option<&'a ObjectRecord> {
        let parent = Some(parent);
        let mut matches = self
            .children
            .range((parent, prefix)..)
            .take_while(|((owner, name), _)| *owner == parent && name.starts_with(prefix))
            .flat_map(|(_, children)| children.iter().copied());
        let child = matches.next()?;
        matches.next().is_none().then_some(child)
    }

    /// The elements of a complete object array, in source order. Each element
    /// is a distinct child of the array with the name of the array.
    pub(crate) fn elements(&self, array: &ObjectRecord) -> Option<Vec<&'a ObjectRecord>> {
        let ObjectPayload::Array { elements, .. } = &array.payload else {
            return None;
        };
        array.payload.is_complete().then_some(())?;
        let mut offsets = BTreeSet::new();
        let mut rows = Vec::new();
        for element_id in elements {
            let element = self.object(object_node_offset(element_id)?)?;
            if element.parent != Some(array.offset)
                || element.name != array.name
                || !offsets.insert(element.offset)
            {
                return None;
            }
            rows.push(element);
        }
        Some(rows)
    }
}

const PRINCIPAL_UNIT_NAME: &str = "principal_sys_units";
const MILLIMETER_NEWTON_SECOND: &str = "millimeter Newton Second (mmNs)";
const INCH_POUND_MASS_SECOND: &str = "Inch lbm Second (Pro/E Default)";
const LEGACY_INCH_TO_MM: f64 = 25.4;
const CENTIMETER_TO_MM: f64 = 10.0;
const LEGACY_LENGTH_UNIT_TYPE: i32 = 0;

/// Active coordinate-unit system selected by a model-level persistence field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PrincipalUnitSystem {
    /// Centimeter, gram, second.
    CentimeterGramSecond,
    /// Millimeter, Newton, second.
    MillimeterNewtonSecond,
    /// Millimeter, kilogram, second.
    MillimeterKilogramSecond,
    /// Inch, pound mass, second.
    InchPoundMassSecond,
    /// A complete legacy `unit_arr` length record with a source-specific scale.
    LegacyLengthScale(cadmpeg_ir::scalar::PositiveReal),
}

impl PrincipalUnitSystem {
    /// Scale from stored coordinate lengths to canonical millimeters.
    pub(crate) fn length_scale_mm(self) -> Option<cadmpeg_ir::scalar::PositiveReal> {
        match self {
            Self::CentimeterGramSecond => cadmpeg_ir::scalar::PositiveReal::new(CENTIMETER_TO_MM),
            Self::MillimeterNewtonSecond | Self::MillimeterKilogramSecond => {
                Some(cadmpeg_ir::scalar::PositiveReal::ONE)
            }
            Self::InchPoundMassSecond => cadmpeg_ir::scalar::PositiveReal::new(LEGACY_INCH_TO_MM),
            Self::LegacyLengthScale(scale) => Some(scale),
        }
    }

    /// The unit the model's lengths are authored in, where the system names
    /// one.
    pub(crate) const fn length_unit(self) -> Option<cadmpeg_ir::design::units::UnitSymbol> {
        use cadmpeg_ir::design::units::UnitSymbol;
        match self {
            Self::CentimeterGramSecond => Some(UnitSymbol::Cm),
            Self::MillimeterNewtonSecond | Self::MillimeterKilogramSecond => Some(UnitSymbol::Mm),
            Self::InchPoundMassSecond => Some(UnitSymbol::In),
            Self::LegacyLengthScale(_) => None,
        }
    }
}

impl std::fmt::Display for PrincipalUnitSystem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CentimeterGramSecond => formatter.write_str("CGS"),
            Self::MillimeterNewtonSecond => formatter.write_str("mmNs"),
            Self::MillimeterKilogramSecond => formatter.write_str("mmKs"),
            Self::InchPoundMassSecond => formatter.write_str("inLbmS"),
            Self::LegacyLengthScale(scale) => {
                write!(formatter, "legacy_length_scale_mm:{:.17}", scale.get())
            }
        }
    }
}

/// One finite legacy type-2 real, stored by its exact IEEE-754 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Real(u64);

impl Real {
    /// Construct a real from its exact stored IEEE-754 bits.
    #[cfg(test)]
    pub(crate) const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    /// Numeric value represented by the stored bits.
    pub(crate) fn value(self) -> f64 {
        f64::from_bits(self.0)
    }
}

impl Serialize for Real {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_f64(self.value())
    }
}

/// One run in a numeric legacy array.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NumericRun<T> {
    /// Number of consecutive array elements carrying `value`.
    pub(crate) count: u32,
    /// Element value.
    pub(crate) value: T,
}

/// Complete semantic payload of one numeric legacy value row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "form", rename_all = "snake_case")]
pub(crate) enum NumericPayload<T> {
    /// One scalar value.
    Scalar {
        /// Scalar value.
        value: T,
    },
    /// A complete multidimensional array, retained as source runs.
    Array(numeric_array::NumericArray<T>),
    /// An array header without element rows, which stores no elements.
    Empty {
        /// Declared extents from outermost to innermost dimension.
        dimensions: Vec<u32>,
    },
}

impl<T> NumericPayload<T> {
    /// Admits source runs whose count sum equals the extent product.
    pub(crate) fn array(dimensions: Vec<u32>, runs: Vec<NumericRun<T>>) -> Option<Self> {
        numeric_array::NumericArray::try_new(dimensions, runs).map(Self::Array)
    }

    /// The value, when the payload is one scalar.
    pub(crate) fn scalar(&self) -> Option<&T> {
        match self {
            Self::Scalar { value } => Some(value),
            Self::Array(_) | Self::Empty { .. } => None,
        }
    }

    /// Number of logical scalar elements represented by this payload.
    pub(crate) fn element_count(&self) -> usize {
        match self {
            Self::Scalar { .. } => 1,
            Self::Array(array) => array.element_count(),
            Self::Empty { .. } => 0,
        }
    }
}

/// One typed legacy attribute value in the scoped object tree.
pub(crate) struct ValueRecord<K: LegacyCode> {
    /// Declared attribute name.
    pub(crate) name: String,
    /// Scope-local declaration identifier.
    pub(crate) attribute_id: u32,
    /// Byte offset of the owning attribute-ID scope.
    pub(crate) scope_offset: usize,
    /// Owning type-0 object node, when the depth tree supplies one.
    pub(crate) parent: Option<usize>,
    /// Object-tree nesting depth of the scalar or array header.
    pub(crate) depth: u32,
    /// Typed value payload.
    pub(crate) payload: K::Payload,
    /// Byte offset of the scalar row or array header.
    pub(crate) offset: usize,
}

impl<K: LegacyCode> std::fmt::Debug for ValueRecord<K>
where
    K::Payload: std::fmt::Debug,
{
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ValueRecord")
            .field("name", &self.name)
            .field("attribute_id", &self.attribute_id)
            .field("scope_offset", &self.scope_offset)
            .field("parent", &self.parent)
            .field("depth", &self.depth)
            .field("payload", &self.payload)
            .field("offset", &self.offset)
            .finish()
    }
}

impl<K: LegacyCode> Clone for ValueRecord<K>
where
    K::Payload: Clone,
{
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            attribute_id: self.attribute_id,
            scope_offset: self.scope_offset,
            parent: self.parent,
            depth: self.depth,
            payload: self.payload.clone(),
            offset: self.offset,
        }
    }
}

impl<K: LegacyCode> PartialEq for ValueRecord<K>
where
    K::Payload: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.attribute_id == other.attribute_id
            && self.scope_offset == other.scope_offset
            && self.parent == other.parent
            && self.depth == other.depth
            && self.payload == other.payload
            && self.offset == other.offset
    }
}

impl<K: LegacyCode> Eq for ValueRecord<K> where K::Payload: Eq {}

/// One run in a type-2 real array.
#[cfg(test)]
pub(crate) type RealRun = NumericRun<Real>;
/// Complete semantic payload of one legacy type-2 value row.
#[cfg(test)]
pub(crate) type RealPayload = NumericPayload<Real>;
/// One completely decoded legacy type-2 attribute value.
pub(crate) type RealRecord = ValueRecord<RealCode>;
/// One run in a type-1 integer array.
#[cfg(test)]
pub(crate) type IntegerRun = NumericRun<i32>;
/// Complete semantic payload of one legacy type-1 value row.
#[cfg(test)]
pub(crate) type IntegerPayload = NumericPayload<i32>;
/// One completely decoded legacy type-1 attribute value.
pub(crate) type IntegerRecord = ValueRecord<IntegerCode>;
/// Complete semantic payload of one unsigned-decimal legacy value.
#[cfg(test)]
type UnsignedPayload = NumericPayload<u32>;
/// One completely decoded legacy type-5 attribute value.
type Type5Record = ValueRecord<Type5Code>;
/// One completely decoded legacy type-6 attribute value.
type Type6Record = ValueRecord<Type6Code>;
/// One completely decoded legacy type-7 attribute value.
type Type7Record = ValueRecord<Type7Code>;
/// One completely decoded legacy type-9 attribute value.
type Type9Record = ValueRecord<Type9Code>;
/// One completely decoded legacy type-11 attribute value.
type Type11Record = ValueRecord<Type11Code>;

/// Structural payload of one legacy type-0 object node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ObjectPayload {
    /// The `->` object token.
    Arrow,
    /// The empty inline-object payload.
    Inline,
    /// The `NULL` object token.
    Null,
    /// A dimensioned object array and its direct element nodes.
    Array {
        /// Array extents from outermost to innermost dimension.
        dimensions: Vec<u32>,
        /// Direct child object identities in source order.
        elements: Vec<String>,
    },
    /// A type-0 payload outside the defined object forms.
    Opaque {
        /// Uninterpreted payload bytes after the attribute identifier.
        bytes: cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>,
    },
}

impl ObjectPayload {
    /// Whether an array has exactly its declared extent product of elements.
    pub(crate) fn is_complete(&self) -> bool {
        let Self::Array {
            dimensions,
            elements,
        } = self
        else {
            return false;
        };
        dimensions
            .iter()
            .try_fold(1u64, |count, dimension| {
                count.checked_mul(u64::from(*dimension))
            })
            .and_then(|count| usize::try_from(count).ok())
            .is_some_and(|count| count == elements.len())
    }
}

impl Serialize for ObjectPayload {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_struct(
            "ObjectPayload",
            match self {
                Self::Array { .. } => 4,
                Self::Opaque { .. } => 2,
                _ => 1,
            },
        )?;
        wire.serialize_field(
            "form",
            match self {
                Self::Arrow => "arrow",
                Self::Inline => "inline",
                Self::Null => "null",
                Self::Array { .. } => "array",
                Self::Opaque { .. } => "opaque",
            },
        )?;
        match self {
            Self::Array {
                dimensions,
                elements,
            } => {
                wire.serialize_field("dimensions", dimensions)?;
                wire.serialize_field("elements", elements)?;
                wire.serialize_field("complete", &self.is_complete())?;
            }
            Self::Opaque { bytes } => wire.serialize_field("bytes", bytes)?,
            _ => {}
        }
        wire.end()
    }
}

/// One legacy type-0 object node in the depth-defined ownership tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectRecord {
    /// Declared attribute name.
    pub(crate) name: String,
    /// Scope-local declaration identifier.
    pub(crate) attribute_id: u32,
    /// Byte offset of the owning attribute-ID scope.
    pub(crate) scope_offset: usize,
    /// Owning type-0 object node, when the depth tree supplies one.
    pub(crate) parent: Option<usize>,
    /// Object-tree nesting depth.
    pub(crate) depth: u32,
    /// Stored object form.
    pub(crate) payload: ObjectPayload,
    /// Byte offset of the value row.
    pub(crate) offset: usize,
}

/// One legacy byte string or null element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "form", rename_all = "snake_case")]
pub(crate) enum StringValue {
    /// The `NULL` token.
    Null,
    /// A byte string that is valid UTF-8.
    Utf8 {
        /// Decoded text. An empty string is a stored empty value.
        text: String,
    },
    /// A byte string whose character encoding is not UTF-8.
    Bytes {
        /// Exact uninterpreted source bytes.
        bytes: NativeBytes<Vec<u8>>,
    },
}

impl StringValue {
    /// Whether the exact bytes could not be decoded as UTF-8.
    pub(crate) fn undecoded_encoding_count(&self) -> usize {
        usize::from(matches!(self, Self::Bytes { .. }))
    }
}

/// Semantic payload of one legacy byte-string value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StringPayload {
    /// One string or null value.
    Scalar {
        /// Stored value.
        value: StringValue,
    },
    /// A dimensioned string array and its direct elements.
    Array {
        /// Declared array dimensions.
        dimensions: Vec<u32>,
        /// Direct source rows, retaining unsupported continuation evidence.
        values: Vec<Result<StringValue, Continuation>>,
        /// Continuation rows attached to the array header.
        continuation: Option<Continuation>,
    },
}

impl Serialize for StringPayload {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_struct(
            "StringPayload",
            match self {
                Self::Scalar { .. } => 2,
                Self::Array { .. } => 4,
            },
        )?;
        match self {
            Self::Scalar { value } => {
                wire.serialize_field("form", "scalar")?;
                wire.serialize_field("value", value)?;
            }
            Self::Array {
                dimensions, values, ..
            } => {
                wire.serialize_field("form", "array")?;
                wire.serialize_field("dimensions", dimensions)?;
                wire.serialize_field(
                    "values",
                    &values
                        .iter()
                        .filter_map(|value| value.as_ref().ok())
                        .collect::<Vec<_>>(),
                )?;
                wire.serialize_field("complete", &self.is_complete())?;
            }
        }
        wire.end()
    }
}

impl StringPayload {
    /// Whether an array without continuation rows, whose element rows all
    /// read, holds a direct element count other than its first extent.
    fn has_wrong_element_count(&self) -> bool {
        let Self::Array {
            dimensions,
            values,
            continuation: None,
        } = self
        else {
            return false;
        };
        values.iter().all(Result::is_ok)
            && dimensions
                .first()
                .and_then(|dimension| usize::try_from(*dimension).ok())
                .is_some_and(|count| count != values.len())
    }

    /// Whether every declared string row has a supported, complete value.
    fn is_complete(&self) -> bool {
        let Self::Array {
            dimensions,
            values,
            continuation,
        } = self
        else {
            return false;
        };
        continuation.is_none()
            && dimensions
                .first()
                .and_then(|dimension| usize::try_from(*dimension).ok())
                .is_some_and(|count| count == values.len())
            && values.iter().all(Result::is_ok)
    }

    /// Number of logical string elements represented by this payload.
    pub(crate) fn element_count(&self) -> usize {
        match self {
            Self::Scalar { .. } => 1,
            Self::Array { values, .. } => values.iter().filter(|value| value.is_ok()).count(),
        }
    }

    /// Number of elements whose character encoding remains uninterpreted.
    pub(crate) fn undecoded_encoding_count(&self) -> usize {
        match self {
            Self::Scalar { value } => value.undecoded_encoding_count(),
            Self::Array { values, .. } => values
                .iter()
                .filter_map(|value| value.as_ref().ok())
                .map(StringValue::undecoded_encoding_count)
                .sum(),
        }
    }
}

/// One decoded legacy byte-string value.
pub(crate) type StringRecord = ValueRecord<StringCode>;
/// One decoded legacy type-3 scalar byte-string value.
type Type3Record = ValueRecord<Type3Code>;
/// One decoded legacy type-4 scalar byte-string value.
type Type4Record = ValueRecord<Type4Code>;

/// One unique `@<name> <id> <type-code>` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttributeDeclaration {
    /// Attribute identifier referenced by value rows in the same scope.
    pub(crate) id: u32,
    /// Attribute name without the leading `@`.
    pub(crate) name: String,
    /// Stored numeric type code.
    pub(crate) type_code: LegacyTypeCode,
    /// Byte offset of the declaration line.
    offset: usize,
}

/// One `<depth> <attribute-id> <payload>` value row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AttributeValue {
    /// Object-tree nesting depth.
    depth: u32,
    /// Identifier of the owning attribute declaration in the same scope.
    attribute_id: u32,
    /// Byte offset of the value row.
    offset: usize,
    /// Byte range of the payload after the second field separator.
    payload: Range<usize>,
    /// Immediately following `$` rows, when present.
    continuation: Option<Continuation>,
    /// Index in the scope's declarations of the row's unique declaration,
    /// set when the scope resolves its rows.
    declaration: usize,
    /// Offset of the owning type-0 object row, set once every scope is read.
    parent: Option<usize>,
}

/// A nonempty sequence of continuation rows following one value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Continuation {
    /// Contiguous source range containing the rows.
    rows: Range<usize>,
    /// Number of rows in the source range.
    count: NonZeroUsize,
}

/// Declarations and values owned by one outer object or named ASCII section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scope {
    /// Complete byte extent scanned for this scope.
    range: Range<usize>,
    /// First declaration for each identifier, in source order.
    declarations: Vec<AttributeDeclaration>,
    /// Value rows whose declaration resolves uniquely in this scope.
    values: Vec<AttributeValue>,
    /// Numeric value rows whose identifier has no unique local declaration.
    unresolved_value_count: usize,
    /// Repeated local identifiers whose name or type code conflicts.
    conflicting_declaration_count: usize,
}

/// Why a legacy value row forms no typed record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowFault {
    /// The row uses a form that has no reading here: a continued scalar, a
    /// type-2 or type-6 array header without element rows, element text
    /// that does not read, or a non-finite real word.
    Unread,
    /// A scalar row without continuation whose text breaks the scalar
    /// grammar of its type.
    Malformed,
    /// An array whose element runs all read and whose run counts do not sum
    /// to the product of its extents.
    Miscounted,
}

/// One legacy value row that forms no typed record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnresolvedRow {
    /// Byte offset of the scalar row or array header.
    pub(crate) offset: usize,
    pub(crate) fault: RowFault,
}

/// Parsed rows and unresolved rows for one legacy declaration type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypedValues<T> {
    /// Complete typed rows in source order.
    pub(crate) rows: Vec<T>,
    /// Source rows not represented by a complete typed value.
    pub(crate) unresolved: Vec<UnresolvedRow>,
}

impl<T> Default for TypedValues<T> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            unresolved: Vec::new(),
        }
    }
}

impl<K: LegacyCode> TypedValues<ValueRecord<K>> {
    /// The id each unresolved row would hold as a record, with its fault.
    pub(crate) fn unresolved_ids(
        &self,
    ) -> impl Iterator<Item = (SerializedOffsetId, RowFault)> + '_ {
        self.unresolved
            .iter()
            .map(|row| (value_record_id::<K>(row.offset), row.fault))
    }
}

/// Structurally resolved legacy ASCII persistence scopes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Persistence {
    /// Outer persistence scope followed by each named ASCII section scope.
    pub(crate) scopes: Vec<Scope>,
    /// Complete finite type-2 scalar and array values in source order.
    pub(crate) real_values: TypedValues<RealRecord>,
    /// Complete type-1 signed-integer scalars and arrays in source order.
    pub(crate) integer_values: TypedValues<IntegerRecord>,
    /// Type-0 object nodes in source order.
    pub(crate) objects: Vec<ObjectRecord>,
    /// Type-0 arrays with direct element rows whose count differs from
    /// the product of their extents.
    pub(crate) incomplete_object_array_count: usize,
    /// Type-0 value rows outside the defined object forms.
    pub(crate) unresolved_object_value_count: usize,
    /// Type-10 byte-string scalars and arrays in source order.
    pub(crate) string_values: Vec<StringRecord>,
    /// Type-10 arrays without continuation rows whose direct element count
    /// differs from the first extent.
    pub(crate) incomplete_string_array_count: usize,
    /// Type-10 rows that use an undefined continuation form.
    pub(crate) unresolved_string_value_count: usize,
    /// Offsets of type-10 scalar rows that form no record.
    pub(crate) unread_string_scalars: Vec<usize>,
    /// Type-3 nullable byte-string scalars in source order.
    pub(crate) type_3_values: TypedValues<Type3Record>,
    /// Type-4 byte-string scalars in source order.
    pub(crate) type_4_values: TypedValues<Type4Record>,
    /// Type-5 unsigned-decimal scalars and arrays in source order.
    pub(crate) type_5_values: TypedValues<Type5Record>,
    /// Type-6 compact-real scalars and arrays in source order.
    pub(crate) type_6_values: TypedValues<Type6Record>,
    /// Type-7 unsigned-decimal scalars and arrays in source order.
    pub(crate) type_7_values: TypedValues<Type7Record>,
    /// Type-9 unsigned-decimal scalars and arrays in source order.
    pub(crate) type_9_values: TypedValues<Type9Record>,
    /// Type-11 unsigned-decimal scalars and arrays in source order.
    pub(crate) type_11_values: TypedValues<Type11Record>,
}

impl Persistence {
    /// The id each type-10 scalar row that forms no record would hold.
    pub(crate) fn unread_string_scalar_ids(&self) -> impl Iterator<Item = SerializedOffsetId> + '_ {
        self.unread_string_scalars
            .iter()
            .map(|&offset| value_record_id::<StringCode>(offset))
    }

    /// The non-blank `model_name` texts in source order. Those of the root
    /// `P_object` name the models that the file depends on; `dependencies`
    /// selects them or all others.
    fn model_names(&self, dependencies: bool) -> Vec<(&StringRecord, &str)> {
        let roots = self
            .objects
            .iter()
            .filter(|object| object.parent.is_none())
            .map(|object| (object.offset, object.name.as_str()))
            .collect::<BTreeMap<_, _>>();
        self.string_values
            .iter()
            .filter(|record| record.name == "model_name")
            .filter(|record| {
                let below_p_object = record.parent.is_some()
                    && roots
                        .range(..=record.offset)
                        .next_back()
                        .is_some_and(|(_, root)| *root == "P_object");
                below_p_object == dependencies
            })
            .filter_map(|record| {
                let StringPayload::Scalar {
                    value: StringValue::Utf8 { text },
                } = &record.payload
                else {
                    return None;
                };
                let text = text.trim();
                (!text.is_empty()).then_some((record, text))
            })
            .collect()
    }

    /// Resolve one unambiguous native model identity from legacy string rows.
    ///
    /// A legacy persistence tree can carry `model_name` in more than one
    /// object, including null placeholders on view records. Prefer the value
    /// that the root `Solid` or `Sld_BasicData` object owns. If that role is
    /// absent, accept one distinct value across the remaining rows; distinct
    /// identities remain unresolved.
    pub(crate) fn model_name(&self) -> Option<(String, usize)> {
        let model_roots = self
            .objects
            .iter()
            .filter(|object| {
                object.parent.is_none()
                    && (object.name.eq_ignore_ascii_case("solid") || object.name == "Sld_BasicData")
            })
            .map(|object| object.offset)
            .collect::<BTreeSet<_>>();
        let names = self.model_names(false);
        let owned = names
            .iter()
            .filter(|(record, _)| {
                record
                    .parent
                    .is_some_and(|parent| model_roots.contains(&parent))
            })
            .copied()
            .collect::<Vec<_>>();
        let candidates = if owned.is_empty() { names } else { owned };
        let (record, text) = candidates.first()?;
        candidates
            .iter()
            .all(|(_, other)| other == text)
            .then(|| ((*text).to_owned(), record.offset))
    }

    /// Return the first non-null source-order `model_name` row.
    ///
    /// This is a source-identity fallback for legacy sections that contain
    /// several scoped model names. [`Self::model_name`] remains the resolver
    /// for relation evaluation and withholds conflicting identities.
    pub(crate) fn first_source_model_name(&self) -> Option<(String, usize)> {
        self.model_names(false)
            .into_iter()
            .filter(|(_, text)| !text.eq_ignore_ascii_case("NULL"))
            .min_by_key(|(record, _)| record.offset)
            .map(|(record, text)| (text.to_owned(), record.offset))
    }

    /// The one model that the root `P_object` names, when it names no other.
    pub(crate) fn sole_dependency_name(&self) -> Option<(String, usize)> {
        let names = self.model_names(true);
        let (record, text) = names.first()?;
        names
            .iter()
            .all(|(_, other)| other == text)
            .then(|| ((*text).to_owned(), record.offset))
    }

    /// Number of unique local attribute declarations across all scopes.
    pub(crate) fn declaration_count(&self) -> usize {
        self.scopes
            .iter()
            .map(|scope| scope.declarations.len())
            .sum()
    }

    /// Number of structurally resolved value rows across all scopes.
    pub(crate) fn value_count(&self) -> usize {
        self.scopes.iter().map(|scope| scope.values.len()).sum()
    }

    /// Number of `$` continuation rows across all resolved values.
    pub(crate) fn continuation_count(&self) -> usize {
        self.scopes
            .iter()
            .flat_map(|scope| &scope.values)
            .map(|value| {
                value
                    .continuation
                    .as_ref()
                    .map_or(0, |continuation| continuation.count.get())
            })
            .sum()
    }

    /// Number of numeric rows without a unique declaration in their scope.
    pub(crate) fn unresolved_value_count(&self) -> usize {
        self.scopes
            .iter()
            .map(|scope| scope.unresolved_value_count)
            .sum()
    }

    /// Number of conflicting declaration identifiers across all scopes.
    pub(crate) fn conflicting_declaration_count(&self) -> usize {
        self.scopes
            .iter()
            .map(|scope| scope.conflicting_declaration_count)
            .sum()
    }

    /// Resolve one unambiguous legacy principal-unit string.
    pub(crate) fn principal_unit_system(&self) -> Option<PrincipalUnitSystem> {
        let mut candidate = None;
        let mut found = false;
        for record in self
            .string_values
            .iter()
            .filter(|record| record.name == PRINCIPAL_UNIT_NAME)
        {
            found = true;
            if candidate.is_some() {
                return None;
            }
            candidate = match &record.payload {
                StringPayload::Scalar {
                    value: StringValue::Utf8 { text },
                } if text == MILLIMETER_NEWTON_SECOND => {
                    Some(PrincipalUnitSystem::MillimeterNewtonSecond)
                }
                StringPayload::Scalar {
                    value: StringValue::Utf8 { text },
                } if text == INCH_POUND_MASS_SECOND => {
                    Some(PrincipalUnitSystem::InchPoundMassSecond)
                }
                _ => return None,
            };
        }
        if found {
            candidate
        } else {
            self.legacy_unit_array_system()
        }
    }

    fn legacy_unit_array_system(&self) -> Option<PrincipalUnitSystem> {
        let tree = ObjectTree::new(
            self.objects
                .iter()
                .filter(|object| object.name == "unit_arr"),
        );
        let mut arrays = self
            .objects
            .iter()
            .filter(|object| object.name == "unit_arr" && object.payload.is_complete());
        let array = arrays.next()?;
        if arrays.next().is_some() {
            return None;
        }
        let first = *tree.elements(array)?.first()?;
        let unit_type = self.unique_integer_scalar(first.offset, "unit_type")?;
        if unit_type != LEGACY_LENGTH_UNIT_TYPE
            || self
                .unique_utf8_scalar(first.offset, "name")
                .is_none_or(str::is_empty)
        {
            return None;
        }
        let factor = self.unique_real_scalar(first.offset, "factor")?;
        let scale_mm = factor * LEGACY_INCH_TO_MM;
        cadmpeg_ir::scalar::PositiveReal::new(scale_mm).map(PrincipalUnitSystem::LegacyLengthScale)
    }

    /// The one integer scalar `name` of the object at `parent`.
    pub(crate) fn unique_integer_scalar(&self, parent: usize, name: &str) -> Option<i32> {
        unique_scalar(&self.integer_values.rows, parent, name).copied()
    }

    /// Whether `object` stores no field `name`, read or unread. A scope that
    /// holds a row of no known field proves no absence.
    pub(crate) fn lacks_field(&self, object: &ObjectRecord, name: &str) -> bool {
        let Some(scope) = self
            .scopes
            .iter()
            .find(|scope| scope.range.start == object.scope_offset)
        else {
            return false;
        };
        scope.unresolved_value_count == 0
            && scope
                .values
                .iter()
                .skip_while(|value| value.offset <= object.offset)
                .take_while(|value| value.depth > object.depth)
                .filter(|value| value.depth == object.depth + 1)
                .all(|value| scope.declaration_of(value).name != name)
    }

    fn unique_real_scalar(&self, parent: usize, name: &str) -> Option<f64> {
        unique_scalar(&self.real_values.rows, parent, name).map(|value| value.value())
    }

    fn unique_utf8_scalar<'a>(&'a self, parent: usize, name: &str) -> Option<&'a str> {
        let mut matches = self
            .string_values
            .iter()
            .filter(|record| record.parent == Some(parent) && record.name == name);
        let record = matches.next()?;
        matches.next().is_none().then_some(())?;
        match &record.payload {
            StringPayload::Scalar {
                value: StringValue::Utf8 { text },
            } => Some(text),
            _ => None,
        }
    }
}

pub(crate) fn line(data: &[u8], start: usize) -> Option<(&[u8], usize)> {
    let bytes = data.get(start..)?;
    let relative_end = bytes.iter().position(|byte| *byte == b'\n');
    let end = relative_end.map_or(data.len(), |end| start + end);
    let next = relative_end.map_or(end, |_| end + 1);
    Some((
        data[start..end]
            .strip_suffix(b"\r")
            .unwrap_or(&data[start..end]),
        next,
    ))
}

pub(crate) fn parse_declaration(line: &[u8]) -> Option<(u32, &str, LegacyTypeCode)> {
    let line = std::str::from_utf8(line).ok()?;
    let mut fields = line.split_ascii_whitespace();
    let name = fields.next()?.strip_prefix('@')?;
    if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_graphic()) {
        return None;
    }
    let id = fields.next()?.parse().ok()?;
    let type_code = LegacyTypeCode::from(fields.next()?.parse::<u8>().ok()?);
    fields.next().is_none().then_some((id, name, type_code))
}

pub(crate) fn starts_with_declaration(data: &[u8], start: usize) -> bool {
    line(data, start)
        .and_then(|(line, _)| parse_declaration(line))
        .is_some()
}

fn decimal(bytes: &[u8], mut offset: usize) -> Option<(u32, usize)> {
    let start = offset;
    let mut value = 0u32;
    while let Some(digit) = bytes.get(offset).filter(|byte| byte.is_ascii_digit()) {
        value = value
            .checked_mul(10)?
            .checked_add(u32::from(*digit - b'0'))?;
        offset += 1;
    }
    (offset > start).then_some((value, offset))
}

fn compact_real(bytes: &[u8]) -> Option<Real> {
    compact_real_bits(bytes)
        .filter(|bits| f64::from_bits(*bits).is_finite())
        .map(Real)
}

/// The binary64 word of a compact-real token, finite or not.
fn compact_real_bits(bytes: &[u8]) -> Option<u64> {
    let (digits, repeat_last) = bytes
        .strip_suffix(b"R")
        .map_or((bytes, false), |digits| (digits, true));
    if digits.is_empty()
        || digits.len() > 16
        || !digits
            .iter()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_lowercase())
    {
        return None;
    }
    let digits = std::str::from_utf8(digits).ok()?;
    let mut bits = u64::from_str_radix(digits, 16).ok()?;
    let fill = if repeat_last { bits & 0x0f } else { 0 };
    for _ in digits.len()..16 {
        bits = bits.checked_shl(4)? | fill;
    }
    Some(bits)
}

/// Whether `bytes` is a compact-real token. A non-finite word is a token.
fn is_compact_real(bytes: &[u8]) -> bool {
    compact_real_bits(bytes).is_some()
}

fn is_signed_integer(bytes: &[u8]) -> bool {
    signed_integer(bytes).is_some()
}

fn is_unsigned_integer(bytes: &[u8]) -> bool {
    unsigned_integer(bytes).is_some()
}

fn signed_integer(bytes: &[u8]) -> Option<i32> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !is_decimal_digits(text.strip_prefix('-').unwrap_or(text)) {
        return None;
    }
    text.parse().ok()
}

fn unsigned_integer(bytes: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !is_decimal_digits(text) {
        return None;
    }
    text.parse().ok()
}

fn array_dimensions(bytes: &[u8]) -> Option<Vec<u32>> {
    let mut dimensions = Vec::new();
    let mut cursor = 0;
    while bytes.get(cursor) == Some(&b'[') {
        let (dimension, after_dimension) = decimal(bytes, cursor + 1)?;
        if dimension == 0 || bytes.get(after_dimension) != Some(&b']') {
            return None;
        }
        dimensions.push(dimension);
        cursor = after_dimension + 1;
    }
    (!dimensions.is_empty() && cursor == bytes.len()).then_some(dimensions)
}

/// Whether run counts that fit the decoder's index width sum to a value
/// other than the extent product that also fits it.
fn runs_break_extents<T>(dimensions: &[u32], runs: &[NumericRun<T>]) -> bool {
    let product = dimensions.iter().try_fold(1_usize, |count, dimension| {
        count.checked_mul(usize::try_from(*dimension).ok()?)
    });
    let sum = runs.iter().try_fold(0_usize, |count, run| {
        count.checked_add(usize::try_from(run.count).ok()?)
    });
    matches!((product, sum), (Some(product), Some(sum)) if product != sum)
}

fn numeric_run<T>(bytes: &[u8], scalar: fn(&[u8]) -> Option<T>) -> Option<NumericRun<T>> {
    if let Some(star) = bytes.iter().position(|byte| *byte == b'*') {
        let (count, after_count) = decimal(bytes, 0)?;
        if count == 0 || after_count != star {
            return None;
        }
        Some(NumericRun {
            count,
            value: scalar(bytes.get(star + 1..)?)?,
        })
    } else {
        Some(NumericRun {
            count: 1,
            value: scalar(bytes)?,
        })
    }
}

fn continuation_numeric_runs<T>(
    bytes: &[u8],
    scalar: fn(&[u8]) -> Option<T>,
) -> Option<Vec<NumericRun<T>>> {
    let mut runs = Vec::new();
    for row in bytes.split(|byte| *byte == b'\n') {
        let row = row.strip_suffix(b"\r").unwrap_or(row);
        let row = row.strip_prefix(b"$")?;
        let mut tokens = row.split(|byte| *byte == b',').peekable();
        while let Some(token) = tokens.next() {
            if token.is_empty() {
                if tokens.peek().is_some() {
                    return None;
                }
                continue;
            }
            let run = numeric_run(token, scalar)?;
            runs.push(run);
        }
    }
    Some(runs)
}

#[cfg(test)]
pub(crate) fn object_node_id(offset: usize) -> String {
    format!("creo:legacy_ascii:object#{offset}")
}

pub(crate) struct SerializedOffsetId {
    pub(crate) namespace: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) offset: usize,
}

impl std::fmt::Display for SerializedOffsetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "creo:{}:{}#{}", self.namespace, self.kind, self.offset)
    }
}

impl Serialize for SerializedOffsetId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

pub(crate) fn serialized_object_node_id(offset: usize) -> SerializedOffsetId {
    SerializedOffsetId {
        namespace: "legacy_ascii",
        kind: "object",
        offset,
    }
}

pub(crate) fn checked_object_node_id(offset: usize) -> String {
    format!("{OBJECT_NODE_ID_PREFIX}{offset}")
}

fn object_node_offset(id: &str) -> Option<usize> {
    id.strip_prefix(OBJECT_NODE_ID_PREFIX)?.parse().ok()
}

const OBJECT_NODE_ID_PREFIX: &str = "creo:legacy_ascii:object#";

impl Scope {
    /// The unique declaration of `value`, a row of this scope.
    fn declaration_of(&self, value: &AttributeValue) -> &AttributeDeclaration {
        &self.declarations[value.declaration]
    }

    /// The attribute of the row at `offset` in this scope.
    fn attribute_at(&self, offset: usize) -> Option<u32> {
        self.values
            .binary_search_by_key(&offset, |value| value.offset)
            .ok()
            .map(|index| self.values[index].attribute_id)
    }
}

/// Set the parent of every row: the nearest preceding type-0 object row of
/// its scope one level shallower.
///
/// Scopes whose ranges overlap read one source row in each of them. Such a
/// row takes, in every scope, the parent that the last of them assigns.
fn link_parent_objects(scopes: &mut [Scope]) {
    for scope in scopes.iter_mut() {
        let Scope {
            declarations,
            values,
            ..
        } = scope;
        let mut active_objects = BTreeMap::<u32, usize>::new();
        for value in values.iter_mut() {
            active_objects.retain(|depth, _| *depth < value.depth);
            value.parent = value
                .depth
                .checked_sub(1)
                .and_then(|depth| active_objects.get(&depth))
                .copied();
            if matches!(
                declarations[value.declaration].type_code,
                LegacyTypeCode::Object
            ) {
                active_objects.insert(value.depth, value.offset);
            }
        }
    }
    let mut ranges = scopes
        .iter()
        .map(|scope| scope.range.clone())
        .collect::<Vec<_>>();
    ranges.sort_by_key(|range| range.start);
    if ranges.windows(2).all(|pair| pair[0].end <= pair[1].start) {
        return;
    }
    let mut parents = BTreeMap::new();
    for value in scopes.iter().flat_map(|scope| &scope.values) {
        if let Some(parent) = value.parent {
            parents.insert(value.offset, parent);
        }
    }
    for value in scopes.iter_mut().flat_map(|scope| &mut scope.values) {
        value.parent = parents.get(&value.offset).copied();
    }
}

fn object_records(data: &[u8], scopes: &[Scope]) -> (Vec<ObjectRecord>, usize, usize) {
    let mut records = Vec::new();
    let mut incomplete_arrays = 0usize;
    let mut unresolved = 0usize;
    for scope in scopes {
        let mut direct_array_elements = BTreeMap::<usize, Vec<usize>>::new();
        for child in &scope.values {
            let Some(parent_offset) = child.parent else {
                continue;
            };
            if matches!(
                scope.declaration_of(child).type_code,
                LegacyTypeCode::Object
            ) && scope.attribute_at(parent_offset) == Some(child.attribute_id)
            {
                match direct_array_elements.entry(parent_offset) {
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let elements = vec![child.offset];
                        entry.insert(elements);
                    }
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        let elements = entry.get_mut();
                        elements.push(child.offset);
                    }
                }
            }
        }
        for value in &scope.values {
            let declaration = scope.declaration_of(value);
            if !matches!(declaration.type_code, LegacyTypeCode::Object) {
                continue;
            }
            let bytes = &data[value.payload.clone()];
            let payload = if bytes == b"->" {
                ObjectPayload::Arrow
            } else if bytes.is_empty() {
                ObjectPayload::Inline
            } else if bytes == b"NULL" {
                ObjectPayload::Null
            } else if let Some(dimensions) = array_dimensions(bytes) {
                let offsets = direct_array_elements
                    .get(&value.offset)
                    .map_or(&[][..], Vec::as_slice);
                let mut elements = Vec::new();
                for offset in offsets {
                    elements.push(checked_object_node_id(*offset));
                }
                let payload = ObjectPayload::Array {
                    dimensions,
                    elements,
                };
                // A header without direct element rows is a stored form
                // that holds no objects.
                incomplete_arrays += usize::from(!offsets.is_empty() && !payload.is_complete());
                payload
            } else {
                unresolved += 1;
                ObjectPayload::Opaque {
                    bytes: bytes.to_vec().into(),
                }
            };
            let name = declaration.name.clone();
            records.push(ObjectRecord {
                name,
                attribute_id: value.attribute_id,
                scope_offset: scope.range.start,
                parent: value.parent,
                depth: value.depth,
                payload,
                offset: value.offset,
            });
        }
    }
    (records, incomplete_arrays, unresolved)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NullToken {
    RepresentsNull,
    RepresentsBytes,
}

fn byte_string_value(bytes: &[u8], null_token: NullToken) -> StringValue {
    if null_token == NullToken::RepresentsNull && bytes == b"NULL" {
        StringValue::Null
    } else if let Ok(text) = std::str::from_utf8(bytes) {
        StringValue::Utf8 {
            text: text.to_owned(),
        }
    } else {
        StringValue::Bytes {
            bytes: bytes.to_vec().into(),
        }
    }
}

fn string_value(bytes: &[u8]) -> StringValue {
    byte_string_value(bytes, NullToken::RepresentsNull)
}

fn scalar_string_records<K: LegacyCode<Payload = StringValue>>(
    data: &[u8],
    scopes: &[Scope],
    identity_kind: ValueKind<K>,
    null_token: NullToken,
) -> TypedValues<ValueRecord<K>> {
    let mut records = Vec::new();
    let mut unresolved = Vec::new();
    for scope in scopes {
        for value in &scope.values {
            let declaration = scope.declaration_of(value);
            if declaration.type_code != declaration_code(identity_kind) {
                continue;
            }
            let Some(bytes) = value
                .continuation
                .is_none()
                .then(|| data.get(value.payload.clone()))
                .flatten()
            else {
                unresolved.push(UnresolvedRow {
                    offset: value.offset,
                    fault: RowFault::Unread,
                });
                continue;
            };
            let payload = byte_string_value(bytes, null_token);
            let name = declaration.name.clone();
            records.push(ValueRecord {
                name,
                attribute_id: value.attribute_id,
                scope_offset: scope.range.start,
                parent: value.parent,
                depth: value.depth,
                payload,
                offset: value.offset,
            });
        }
    }
    TypedValues {
        rows: records,
        unresolved,
    }
}

fn string_records(data: &[u8], scopes: &[Scope]) -> (Vec<StringRecord>, usize, usize, Vec<usize>) {
    let mut records = Vec::new();
    let mut incomplete_arrays = 0usize;
    let mut unresolved = 0usize;
    let mut unread_scalars = Vec::new();
    for scope in scopes {
        let mut active_arrays = BTreeMap::<u32, (usize, u32)>::new();
        let mut array_children = BTreeMap::<usize, Vec<&AttributeValue>>::new();
        let mut array_element_offsets = BTreeSet::new();
        for value in &scope.values {
            active_arrays.retain(|depth, _| *depth < value.depth);
            let array_parent = value.depth.checked_sub(1).and_then(|depth| {
                active_arrays
                    .get(&depth)
                    .filter(|(_, attribute_id)| *attribute_id == value.attribute_id)
                    .map(|(offset, _)| *offset)
            });
            if let Some(parent_offset) = array_parent {
                match array_children.entry(parent_offset) {
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let children = vec![value];
                        entry.insert(children);
                    }
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        let children = entry.get_mut();
                        children.push(value);
                    }
                }
                array_element_offsets.insert(value.offset);
                continue;
            }
            if matches!(
                scope.declaration_of(value).type_code,
                LegacyTypeCode::String
            ) && array_dimensions(&data[value.payload.clone()]).is_some()
            {
                active_arrays.insert(value.depth, (value.offset, value.attribute_id));
            }
        }

        for value in &scope.values {
            if array_element_offsets.contains(&value.offset) {
                continue;
            }
            let declaration = scope.declaration_of(value);
            if !matches!(declaration.type_code, LegacyTypeCode::String) {
                continue;
            }
            let bytes = &data[value.payload.clone()];
            let payload = if let Some(dimensions) = array_dimensions(bytes) {
                let children = array_children
                    .get(&value.offset)
                    .map_or(&[][..], Vec::as_slice);
                let mut values = Vec::new();
                for child in children {
                    if let Some(continuation) = &child.continuation {
                        unresolved += 1;
                        values.push(Err(continuation.clone()));
                    } else {
                        values.push(Ok(string_value(&data[child.payload.clone()])));
                    }
                }
                unresolved += usize::from(value.continuation.is_some());
                let payload = StringPayload::Array {
                    dimensions,
                    values,
                    continuation: value.continuation.clone(),
                };
                incomplete_arrays += usize::from(payload.has_wrong_element_count());
                payload
            } else {
                if value.continuation.is_some() {
                    unresolved += 1;
                    unread_scalars.push(value.offset);
                    continue;
                }
                StringPayload::Scalar {
                    value: string_value(bytes),
                }
            };
            let name = declaration.name.clone();
            records.push(ValueRecord {
                name,
                attribute_id: value.attribute_id,
                scope_offset: scope.range.start,
                parent: value.parent,
                depth: value.depth,
                payload,
                offset: value.offset,
            });
        }
    }
    (records, incomplete_arrays, unresolved, unread_scalars)
}

/// The scalar reader of a numeric type and the test of its scalar grammar.
struct ScalarGrammar<T> {
    /// The typed value of a scalar token, where it has one.
    read: fn(&[u8]) -> Option<T>,
    /// Whether a token is written in the scalar grammar of the type.
    written: fn(&[u8]) -> bool,
}

fn numeric_records<K, T>(
    data: &[u8],
    scopes: &[Scope],
    identity_kind: ValueKind<K>,
    grammar: &ScalarGrammar<T>,
) -> TypedValues<ValueRecord<K>>
where
    K: LegacyCode<Payload = NumericPayload<T>>,
{
    let scalar = grammar.read;
    let mut records = Vec::new();
    let mut unresolved = Vec::new();
    for scope in scopes {
        let mut index = 0;
        while let Some(value) = scope.values.get(index) {
            let declaration = scope.declaration_of(value);
            if declaration.type_code != declaration_code(identity_kind) {
                index += 1;
                continue;
            }
            let row = |fault| UnresolvedRow {
                offset: value.offset,
                fault,
            };
            let Some(payload_bytes) = data.get(value.payload.clone()) else {
                unresolved.push(row(RowFault::Unread));
                index += 1;
                continue;
            };
            let (payload, next_index) = if let Some(dimensions) = array_dimensions(payload_bytes) {
                // The direct element rows of a one-element array belong to
                // its header, whether or not they read.
                let mut next_index = index + 1;
                let mut runs = Vec::new();
                let mut elements_read = true;
                if let Some(continuation) = &value.continuation {
                    match data
                        .get(continuation.rows.clone())
                        .and_then(|bytes| continuation_numeric_runs(bytes, scalar))
                    {
                        Some(read) => runs = read,
                        None => elements_read = false,
                    }
                } else if dimensions.as_slice() == [1] {
                    while let Some(child) = scope.values.get(next_index).filter(|child| {
                        child.attribute_id == value.attribute_id
                            && value.depth.checked_add(1) == Some(child.depth)
                    }) {
                        let run = child
                            .continuation
                            .is_none()
                            .then(|| data.get(child.payload.clone()))
                            .flatten()
                            .and_then(|bytes| numeric_run(bytes, scalar));
                        match run {
                            Some(run) => runs.push(run),
                            None => elements_read = false,
                        }
                        next_index += 1;
                    }
                }
                let fault = if elements_read
                    && (value.continuation.is_some() || !runs.is_empty())
                    && runs_break_extents(&dimensions, &runs)
                {
                    RowFault::Miscounted
                } else {
                    RowFault::Unread
                };
                let header_only = elements_read && value.continuation.is_none() && runs.is_empty();
                let payload = if header_only {
                    Some(NumericPayload::Empty { dimensions })
                } else {
                    elements_read
                        .then(|| NumericPayload::array(dimensions, runs))
                        .flatten()
                };
                let Some(payload) = payload else {
                    unresolved.push(row(fault));
                    index = next_index;
                    continue;
                };
                (payload, next_index)
            } else {
                let fault = if value.continuation.is_none() && !(grammar.written)(payload_bytes) {
                    RowFault::Malformed
                } else {
                    RowFault::Unread
                };
                let Some(scalar_value) = value
                    .continuation
                    .is_none()
                    .then(|| scalar(payload_bytes))
                    .flatten()
                else {
                    unresolved.push(row(fault));
                    index += 1;
                    continue;
                };
                (
                    NumericPayload::Scalar {
                        value: scalar_value,
                    },
                    index + 1,
                )
            };
            let name = declaration.name.clone();
            records.push(ValueRecord {
                name,
                attribute_id: value.attribute_id,
                scope_offset: scope.range.start,
                parent: value.parent,
                depth: value.depth,
                payload,
                offset: value.offset,
            });
            index = next_index;
        }
    }
    TypedValues {
        rows: records,
        unresolved,
    }
}

fn value(line: &[u8], line_offset: usize) -> Option<AttributeValue> {
    let (depth, after_depth) = decimal(line, 0)?;
    if line.get(after_depth) != Some(&b' ') {
        return None;
    }
    let (attribute_id, after_attribute) = decimal(line, after_depth + 1)?;
    let payload_start = if after_attribute == line.len() {
        after_attribute
    } else {
        if line.get(after_attribute) != Some(&b' ') {
            return None;
        }
        after_attribute + 1
    };
    Some(AttributeValue {
        depth,
        attribute_id,
        offset: line_offset,
        payload: line_offset + payload_start..line_offset + line.len(),
        continuation: None,
        declaration: 0,
        parent: None,
    })
}

fn scan_scope(data: &[u8], range: Range<usize>) -> Result<Scope, CodecError> {
    if range.end > data.len() {
        return Err(CodecError::malformed(format!(
            "creo legacy persistence scope at offset {} declares end {}, past the file length {}",
            range.start,
            range.end,
            data.len(),
        )));
    }
    let mut declarations = Vec::<AttributeDeclaration>::new();
    let mut declaration_indices = BTreeMap::<u32, usize>::new();
    let mut conflicting_ids = BTreeSet::<u32>::new();
    let mut candidates = Vec::<AttributeValue>::new();
    let mut continuation_owner = None::<usize>;
    let mut next = range.start;

    while next < range.end {
        let line_offset = next;
        let Some((current, after_line)) = line(&data[..range.end], next) else {
            break;
        };
        next = after_line;
        if current == b"#END_OF_UGC" {
            break;
        }
        if current.starts_with(b"$") {
            if let Some(owner) = continuation_owner {
                let value = &mut candidates[owner];
                match &mut value.continuation {
                    Some(continuation) => {
                        continuation.rows.end = line_offset + current.len();
                        continuation.count =
                            continuation.count.checked_add(1).ok_or_else(|| {
                                CodecError::malformed(
                                    "creo legacy continuation count exceeds usize",
                                )
                            })?;
                    }
                    None => {
                        value.continuation = Some(Continuation {
                            rows: line_offset..line_offset + current.len(),
                            count: NonZeroUsize::MIN,
                        });
                    }
                }
            }
            continue;
        }
        continuation_owner = None;

        if let Some((id, name, type_code)) = parse_declaration(current) {
            if let Some(index) = declaration_indices.get(&id).copied() {
                let previous = &declarations[index];
                if (previous.name != name || previous.type_code != type_code)
                    && !conflicting_ids.contains(&id)
                {
                    conflicting_ids.insert(id);
                }
            } else {
                let name = name.to_owned();
                declaration_indices.insert(id, declarations.len());
                declarations.push(AttributeDeclaration {
                    id,
                    name,
                    type_code,
                    offset: line_offset,
                });
            }
            continue;
        }
        if let Some(value) = value(current, line_offset) {
            continuation_owner = Some(candidates.len());
            candidates.push(value);
        }
    }

    let candidate_count = candidates.len();
    candidates.retain_mut(|value| match declaration_indices.get(&value.attribute_id) {
        Some(index) if !conflicting_ids.contains(&value.attribute_id) => {
            value.declaration = *index;
            true
        }
        _ => false,
    });
    Ok(Scope {
        range,
        declarations,
        unresolved_value_count: candidate_count - candidates.len(),
        values: candidates,
        conflicting_declaration_count: conflicting_ids.len(),
    })
}

/// Scan independently scoped legacy ASCII record extents.
pub(crate) fn scan(
    data: &[u8],
    ranges: impl IntoIterator<Item = Range<usize>>,
) -> Result<Persistence, CodecError> {
    let mut scopes = Vec::new();
    for range in ranges {
        if range.start < range.end && range.start < data.len() {
            scopes.push(scan_scope(data, range)?);
        }
    }
    link_parent_objects(&mut scopes);
    let (objects, incomplete_object_array_count, unresolved_object_value_count) =
        object_records(data, &scopes);
    let (
        string_values,
        incomplete_string_array_count,
        unresolved_string_value_count,
        unread_string_scalars,
    ) = string_records(data, &scopes);
    let type_3_values =
        scalar_string_records(data, &scopes, ValueKind::TYPE3, NullToken::RepresentsNull);
    let type_4_values =
        scalar_string_records(data, &scopes, ValueKind::TYPE4, NullToken::RepresentsBytes);
    let real = ScalarGrammar {
        read: compact_real,
        written: is_compact_real,
    };
    let signed = ScalarGrammar {
        read: signed_integer,
        written: is_signed_integer,
    };
    let unsigned = ScalarGrammar {
        read: unsigned_integer,
        written: is_unsigned_integer,
    };
    let real_values = numeric_records(data, &scopes, ValueKind::REAL, &real);
    let integer_values = numeric_records(data, &scopes, ValueKind::INTEGER, &signed);
    let type_5_values = numeric_records(data, &scopes, ValueKind::TYPE5, &unsigned);
    let type_6_values = numeric_records(data, &scopes, ValueKind::TYPE6, &real);
    let type_7_values = numeric_records(data, &scopes, ValueKind::TYPE7, &unsigned);
    let type_9_values = numeric_records(data, &scopes, ValueKind::TYPE9, &unsigned);
    let type_11_values = numeric_records(data, &scopes, ValueKind::TYPE11, &unsigned);
    Ok(Persistence {
        scopes,
        real_values,
        integer_values,
        objects,
        incomplete_object_array_count,
        unresolved_object_value_count,
        string_values,
        incomplete_string_array_count,
        unresolved_string_value_count,
        unread_string_scalars,
        type_3_values,
        type_4_values,
        type_5_values,
        type_6_values,
        type_7_values,
        type_9_values,
        type_11_values,
    })
}

impl<K: LegacyCode> ValueRecord<K> {
    /// Native identity derived from the source offset.
    pub(crate) fn id(&self) -> SerializedOffsetId {
        value_record_id::<K>(self.offset)
    }
}

fn value_record_id<K: LegacyCode>(offset: usize) -> SerializedOffsetId {
    SerializedOffsetId {
        namespace: "legacy_ascii",
        kind: K::CODE.identity_token(),
        offset,
    }
}

impl<K: LegacyCode> Serialize for ValueRecord<K>
where
    K::Payload: Serialize,
{
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_struct("ValueRecord", 8)?;
        wire.serialize_field("id", &self.id())?;
        wire.serialize_field("name", &self.name)?;
        wire.serialize_field("attribute_id", &self.attribute_id)?;
        wire.serialize_field("scope_offset", &self.scope_offset)?;
        wire.serialize_field("parent", &self.parent.map(serialized_object_node_id))?;
        wire.serialize_field("depth", &self.depth)?;
        wire.serialize_field("payload", &self.payload)?;
        wire.serialize_field("offset", &self.offset)?;
        wire.end()
    }
}

impl ObjectRecord {
    /// Native identity derived from the source offset.
    pub(crate) fn id(&self) -> SerializedOffsetId {
        serialized_object_node_id(self.offset)
    }
}

impl Serialize for ObjectRecord {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_struct("ObjectRecord", 8)?;
        wire.serialize_field("id", &self.id())?;
        wire.serialize_field("name", &self.name)?;
        wire.serialize_field("attribute_id", &self.attribute_id)?;
        wire.serialize_field("scope_offset", &self.scope_offset)?;
        wire.serialize_field("parent", &self.parent.map(serialized_object_node_id))?;
        wire.serialize_field("depth", &self.depth)?;
        wire.serialize_field("payload", &self.payload)?;
        wire.serialize_field("offset", &self.offset)?;
        wire.end()
    }
}

/// A legacy declaration code carried at the type level.
pub(crate) trait LegacyCode: Copy + Eq + std::fmt::Debug {
    /// The declaration code whose value rows carry this identity.
    const CODE: LegacyTypeCode;
    /// The payload shape stored by a value row of this code.
    type Payload;
}

macro_rules! legacy_code {
    ($(#[$doc:meta])* $name:ident, $code:ident, $payload:ty) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) struct $name;

        impl LegacyCode for $name {
            const CODE: LegacyTypeCode = LegacyTypeCode::$code;
            type Payload = $payload;
        }
    };
}

legacy_code!(
    /// The type-1 signed-integer declaration code.
    IntegerCode, Integer, NumericPayload<i32>
);
legacy_code!(
    /// The type-2 compact-real declaration code.
    RealCode, Real, NumericPayload<Real>
);
legacy_code!(
    /// The type-3 nullable byte-string declaration code.
    Type3Code, NullableString, StringValue
);
legacy_code!(
    /// The type-4 byte-string declaration code.
    Type4Code, ByteString, StringValue
);
legacy_code!(
    /// The type-5 unsigned-decimal declaration code.
    Type5Code, Unsigned5, NumericPayload<u32>
);
legacy_code!(
    /// The type-6 compact-real declaration code.
    Type6Code, Real6, NumericPayload<Real>
);
legacy_code!(
    /// The type-7 unsigned-decimal declaration code.
    Type7Code, Unsigned7, NumericPayload<u32>
);
legacy_code!(
    /// The type-9 unsigned-decimal declaration code.
    Type9Code, Unsigned9, NumericPayload<u32>
);
legacy_code!(
    /// The type-10 byte-string declaration code.
    StringCode, String, StringPayload
);
legacy_code!(
    /// The type-11 unsigned-decimal declaration code.
    Type11Code, Unsigned11, NumericPayload<u32>
);

/// Identity marker naming one legacy declaration code.
#[derive(Debug, PartialEq, Eq)]
struct ValueKind<K>(std::marker::PhantomData<fn() -> K>);

impl<K> Copy for ValueKind<K> {}

impl<K> Clone for ValueKind<K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K: LegacyCode> ValueKind<K> {
    const KIND: Self = Self(std::marker::PhantomData);
}

/// The declaration code named by an identity marker.
fn declaration_code<K: LegacyCode>(_kind: ValueKind<K>) -> LegacyTypeCode {
    K::CODE
}

impl ValueKind<IntegerCode> {
    /// Identity token for integer values.
    const INTEGER: Self = Self::KIND;
}

impl ValueKind<RealCode> {
    /// Identity token for real values.
    const REAL: Self = Self::KIND;
}

impl ValueKind<Type6Code> {
    /// Identity token for `type_6` values.
    const TYPE6: Self = Self::KIND;
}

impl ValueKind<Type5Code> {
    /// Identity token for `type_5` values.
    const TYPE5: Self = Self::KIND;
}

impl ValueKind<Type7Code> {
    /// Identity token for `type_7` values.
    const TYPE7: Self = Self::KIND;
}

impl ValueKind<Type9Code> {
    /// Identity token for `type_9` values.
    const TYPE9: Self = Self::KIND;
}

impl ValueKind<Type11Code> {
    /// Identity token for `type_11` values.
    const TYPE11: Self = Self::KIND;
}

impl ValueKind<Type3Code> {
    /// Identity token for `type_3` values.
    const TYPE3: Self = Self::KIND;
}

impl ValueKind<Type4Code> {
    /// Identity token for `type_4` values.
    const TYPE4: Self = Self::KIND;
}

#[cfg(test)]
mod tests;
