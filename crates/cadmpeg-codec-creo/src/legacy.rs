// SPDX-License-Identifier: Apache-2.0
//! Structural grammar for legacy ASCII persistence records.

use cadmpeg_core::decode::{insert_unique, unique_index};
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
mod euc_jp;
mod numeric_array;
pub(crate) mod type_code;
use type_code::LegacyTypeCode;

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

pub(crate) struct ObjectTree<'a> {
    by_offset: HashMap<usize, Option<&'a ObjectRecord>>,
    children: BTreeMap<(Option<usize>, &'a str), Vec<&'a ObjectRecord>>,
}

impl<'a> ObjectTree<'a> {
    pub(crate) fn new(objects: impl IntoIterator<Item = &'a ObjectRecord>) -> Self {
        let mut by_offset = HashMap::new();
        let mut children = BTreeMap::<_, Vec<_>>::new();
        for object in objects {
            insert_unique(&mut by_offset, object.offset, object);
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

    pub(crate) fn children<'s>(
        &'s self,
        parent: Option<usize>,
        name: &'s str,
    ) -> &'s [&'a ObjectRecord] {
        self.children
            .get(&(parent, name))
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn child(&self, parent: Option<usize>, name: &str) -> Option<&'a ObjectRecord> {
        match self.children(parent, name) {
            [child] => Some(child),
            _ => None,
        }
    }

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

    pub(crate) fn array_elements(
        &self,
        parent: Option<usize>,
        name: &str,
    ) -> Option<Vec<&'a ObjectRecord>> {
        let array = self.child(parent, name)?;
        let ObjectPayload::Array { dimensions, .. } = &array.payload else {
            return None;
        };
        (dimensions.len() == 1).then_some(())?;
        self.elements(array)
    }
}

const PRINCIPAL_UNIT_NAME: &str = "principal_sys_units";
const MILLIMETER_NEWTON_SECOND: &str = "millimeter Newton Second (mmNs)";
const INCH_POUND_MASS_SECOND: &str = "Inch lbm Second (Pro/E Default)";
const LEGACY_INCH_TO_MM: f64 = 25.4;
const CENTIMETER_TO_MM: f64 = 10.0;
const LEGACY_LENGTH_UNIT_TYPE: i32 = 0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PrincipalUnitSystem {
    CentimeterGramSecond,
    MillimeterNewtonSecond,
    MillimeterKilogramSecond,
    InchPoundMassSecond,
    LegacyLengthScale(cadmpeg_ir::scalar::PositiveReal),
}

impl PrincipalUnitSystem {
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
#[derive(Debug, Clone, PartialEq, Eq)]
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

impl<T: Serialize> Serialize for NumericPayload<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let count = match self {
            Self::Array(_) => 3,
            Self::Scalar { .. } | Self::Empty { .. } => 2,
        };
        let mut wire = serializer.serialize_struct("NumericPayload", count)?;
        match self {
            Self::Scalar { value } => {
                wire.serialize_field("form", "scalar")?;
                wire.serialize_field("value", value)?;
            }
            Self::Array(array) => {
                wire.serialize_field("dimensions", array.dimensions())?;
                wire.serialize_field("form", "array")?;
                wire.serialize_field("runs", array.runs())?;
            }
            Self::Empty { dimensions } => {
                wire.serialize_field("dimensions", dimensions)?;
                wire.serialize_field("form", "empty")?;
            }
        }
        wire.end()
    }
}

impl<T> NumericPayload<T> {
    #[cfg(test)]
    pub(crate) fn array(dimensions: Vec<u32>, runs: Vec<NumericRun<T>>) -> Option<Self> {
        numeric_array::NumericArray::try_new(dimensions, runs)
            .ok()
            .map(Self::Array)
    }

    pub(crate) fn scalar(&self) -> Option<&T> {
        match self {
            Self::Scalar { value } => Some(value),
            Self::Array(_) | Self::Empty { .. } => None,
        }
    }

    pub(crate) fn element_count(&self) -> usize {
        match self {
            Self::Scalar { .. } => 1,
            Self::Array(array) => array.element_count(),
            Self::Empty { .. } => 0,
        }
    }
}

pub(crate) struct ValueRecord<K: LegacyCode> {
    pub(crate) name: String,
    pub(crate) attribute_id: u32,
    pub(crate) scope_offset: usize,
    pub(crate) parent: Option<usize>,
    pub(crate) depth: u32,
    pub(crate) payload: K::Payload,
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

#[cfg(test)]
pub(crate) type RealRun = NumericRun<Real>;
#[cfg(test)]
pub(crate) type RealPayload = NumericPayload<Real>;
pub(crate) type RealRecord = ValueRecord<RealCode>;
#[cfg(test)]
pub(crate) type IntegerPayload = NumericPayload<i32>;
pub(crate) type IntegerRecord = ValueRecord<IntegerCode>;
type Type5Record = ValueRecord<Type5Code>;
type Type6Record = ValueRecord<Type6Code>;
type Type7Record = ValueRecord<Type7Code>;
type Type9Record = ValueRecord<Type9Code>;
type Type11Record = ValueRecord<Type11Code>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ObjectPayload {
    Arrow,
    Inline,
    Null,
    Array {
        dimensions: Vec<u32>,
        elements: Vec<String>,
    },
    /// A type-0 payload outside the defined object forms.
    Opaque {
        bytes: cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>,
    },
}

impl ObjectPayload {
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
        match self {
            Self::Arrow => wire.serialize_field("form", "arrow")?,
            Self::Inline => wire.serialize_field("form", "inline")?,
            Self::Null => wire.serialize_field("form", "null")?,
            Self::Array {
                dimensions,
                elements,
            } => {
                wire.serialize_field("complete", &self.is_complete())?;
                wire.serialize_field("dimensions", dimensions)?;
                wire.serialize_field("elements", elements)?;
                wire.serialize_field("form", "array")?;
            }
            Self::Opaque { bytes } => {
                wire.serialize_field("bytes", bytes)?;
                wire.serialize_field("form", "opaque")?;
            }
        }
        wire.end()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectRecord {
    pub(crate) name: String,
    pub(crate) attribute_id: u32,
    pub(crate) scope_offset: usize,
    pub(crate) parent: Option<usize>,
    pub(crate) depth: u32,
    pub(crate) payload: ObjectPayload,
    pub(crate) offset: usize,
}

/// One legacy byte string or null element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StringValue {
    /// The `NULL` token.
    Null,
    /// A byte string that is valid UTF-8.
    Utf8 {
        /// Decoded text. An empty string is a stored empty value.
        text: String,
    },
    /// A byte string that the persistence's kana evidence selects as EUC-JP.
    EucJp {
        /// Decoded text.
        text: String,
        /// Exact source bytes.
        bytes: NativeBytes<Vec<u8>>,
    },
    /// A byte string whose character encoding is not known.
    Bytes {
        /// Exact uninterpreted source bytes.
        bytes: NativeBytes<Vec<u8>>,
    },
}

impl Serialize for StringValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let count = match self {
            Self::Null => 1,
            Self::Utf8 { .. } | Self::Bytes { .. } => 2,
            Self::EucJp { .. } => 3,
        };
        let mut wire = serializer.serialize_struct("StringValue", count)?;
        match self {
            Self::Null => wire.serialize_field("form", "null")?,
            Self::Utf8 { text } => {
                wire.serialize_field("form", "utf8")?;
                wire.serialize_field("text", text)?;
            }
            Self::EucJp { text, bytes } => {
                wire.serialize_field("bytes", bytes)?;
                wire.serialize_field("form", "euc_jp")?;
                wire.serialize_field("text", text)?;
            }
            Self::Bytes { bytes } => {
                wire.serialize_field("bytes", bytes)?;
                wire.serialize_field("form", "bytes")?;
            }
        }
        wire.end()
    }
}

impl StringValue {
    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Self::Utf8 { text } | Self::EucJp { text, .. } => Some(text),
            Self::Null | Self::Bytes { .. } => None,
        }
    }

    pub(crate) fn undecoded_encoding_count(&self) -> usize {
        usize::from(matches!(self, Self::Bytes { .. }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StringPayload {
    Scalar {
        value: StringValue,
    },
    Array {
        dimensions: Vec<u32>,
        values: Vec<Result<StringValue, Continuation>>,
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
                wire.serialize_field("complete", &self.is_complete())?;
                wire.serialize_field("dimensions", dimensions)?;
                wire.serialize_field("form", "array")?;
                wire.serialize_field(
                    "values",
                    &values
                        .iter()
                        .filter_map(|value| value.as_ref().ok())
                        .collect::<Vec<_>>(),
                )?;
            }
        }
        wire.end()
    }
}

impl StringPayload {
    fn values_mut(&mut self) -> impl Iterator<Item = &mut StringValue> {
        let (scalar, array) = match self {
            Self::Scalar { value } => (Some(value), None),
            Self::Array { values, .. } => (None, Some(values)),
        };
        scalar.into_iter().chain(
            array
                .into_iter()
                .flatten()
                .filter_map(|value| value.as_mut().ok()),
        )
    }

    fn decoded_array_counts(&self) -> Option<(usize, usize)> {
        let Self::Array {
            dimensions,
            values,
            continuation: None,
        } = self
        else {
            return None;
        };
        if !values.iter().all(Result::is_ok) {
            return None;
        }
        let declared = usize::try_from(*dimensions.first()?).ok()?;
        Some((declared, values.len()))
    }

    fn has_wrong_element_count(&self) -> bool {
        self.decoded_array_counts()
            .is_some_and(|(declared, actual)| declared != actual)
    }

    fn is_complete(&self) -> bool {
        self.decoded_array_counts()
            .is_some_and(|(declared, actual)| declared == actual)
    }

    pub(crate) fn unread_continuation_count(&self) -> usize {
        let Self::Array {
            values,
            continuation,
            ..
        } = self
        else {
            return 0;
        };
        usize::from(continuation.is_some()) + values.iter().filter(|value| value.is_err()).count()
    }

    pub(crate) fn element_count(&self) -> usize {
        match self {
            Self::Scalar { .. } => 1,
            Self::Array { values, .. } => values.iter().filter(|value| value.is_ok()).count(),
        }
    }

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

pub(crate) type StringRecord = ValueRecord<StringCode>;
type Type3Record = ValueRecord<Type3Code>;
type Type4Record = ValueRecord<Type4Code>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttributeDeclaration {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) type_code: LegacyTypeCode,
    offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AttributeValue {
    depth: u32,
    attribute_id: u32,
    offset: usize,
    payload: Range<usize>,
    continuation: Option<Continuation>,
    declaration: usize,
    /// Offset of the owning type-0 object row, set once every scope is read.
    parent: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Continuation {
    rows: Range<usize>,
    count: NonZeroUsize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scope {
    range: Range<usize>,
    declarations: Vec<AttributeDeclaration>,
    values: Vec<AttributeValue>,
    unresolved_value_count: usize,
    conflicting_declaration_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowFault {
    /// The row uses a form that has no reading here: a continued scalar, a
    /// type-2 or type-6 array header without element rows, element text
    /// that does not read, or a non-finite real word.
    Unread,
    Malformed,
    Miscounted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnresolvedRow {
    pub(crate) offset: usize,
    pub(crate) fault: RowFault,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypedValues<T> {
    pub(crate) rows: Vec<T>,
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
    pub(crate) fn unresolved_ids(
        &self,
    ) -> impl Iterator<Item = (SerializedOffsetId, RowFault)> + '_ {
        self.unresolved
            .iter()
            .map(|row| (value_record_id::<K>(row.offset), row.fault))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Persistence {
    pub(crate) scopes: Vec<Scope>,
    pub(crate) real_values: TypedValues<RealRecord>,
    pub(crate) integer_values: TypedValues<IntegerRecord>,
    pub(crate) objects: Vec<ObjectRecord>,
    pub(crate) string_values: Vec<StringRecord>,
    pub(crate) unread_string_scalars: Vec<usize>,
    pub(crate) type_3_values: TypedValues<Type3Record>,
    pub(crate) type_4_values: TypedValues<Type4Record>,
    pub(crate) type_5_values: TypedValues<Type5Record>,
    pub(crate) type_6_values: TypedValues<Type6Record>,
    pub(crate) type_7_values: TypedValues<Type7Record>,
    pub(crate) type_9_values: TypedValues<Type9Record>,
    pub(crate) type_11_values: TypedValues<Type11Record>,
}

impl Persistence {
    /// The object arrays whose direct elements do not fill their extents.
    pub(crate) fn incomplete_object_arrays(&self) -> impl Iterator<Item = &ObjectRecord> {
        self.objects.iter().filter(|record| {
            matches!(&record.payload, ObjectPayload::Array { elements, .. } if !elements.is_empty())
                && !record.payload.is_complete()
        })
    }

    /// The object rows whose payload has no known form.
    pub(crate) fn unresolved_objects(&self) -> impl Iterator<Item = &ObjectRecord> {
        self.objects
            .iter()
            .filter(|record| matches!(record.payload, ObjectPayload::Opaque { .. }))
    }

    /// The string arrays whose direct elements do not fill their first extent.
    pub(crate) fn incomplete_string_arrays(&self) -> impl Iterator<Item = &StringRecord> {
        self.string_values
            .iter()
            .filter(|record| record.payload.has_wrong_element_count())
    }

    /// The string rows, elements included, with a continuation that has no known form.
    pub(crate) fn unresolved_string_value_count(&self) -> usize {
        let arrays = self.string_values.iter();
        self.unread_string_scalars.len()
            + arrays
                .map(|record| record.payload.unread_continuation_count())
                .sum::<usize>()
    }

    pub(crate) fn unread_string_scalar_ids(&self) -> impl Iterator<Item = SerializedOffsetId> + '_ {
        self.unread_string_scalars
            .iter()
            .map(|&offset| value_record_id::<StringCode>(offset))
    }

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
                let StringPayload::Scalar { value } = &record.payload else {
                    return None;
                };
                let text = value.text()?.trim();
                (!text.is_empty() && !text.eq_ignore_ascii_case("NULL")).then_some((record, text))
            })
            .collect()
    }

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

    pub(crate) fn first_source_model_name(&self) -> Option<(String, usize)> {
        self.model_names(false)
            .into_iter()
            .min_by_key(|(record, _)| record.offset)
            .map(|(record, text)| (text.to_owned(), record.offset))
    }

    pub(crate) fn sole_dependency_name(&self) -> Option<(String, usize)> {
        let names = self.model_names(true);
        let (record, text) = names.first()?;
        names
            .iter()
            .all(|(_, other)| other == text)
            .then(|| ((*text).to_owned(), record.offset))
    }

    pub(crate) fn declaration_count(&self) -> usize {
        self.scopes
            .iter()
            .map(|scope| scope.declarations.len())
            .sum()
    }

    pub(crate) fn value_count(&self) -> usize {
        self.scopes.iter().map(|scope| scope.values.len()).sum()
    }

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

    pub(crate) fn unresolved_value_count(&self) -> usize {
        self.scopes
            .iter()
            .map(|scope| scope.unresolved_value_count)
            .sum()
    }

    pub(crate) fn conflicting_declaration_count(&self) -> usize {
        self.scopes
            .iter()
            .map(|scope| scope.conflicting_declaration_count)
            .sum()
    }

    pub(crate) fn principal_unit_system(&self) -> Option<PrincipalUnitSystem> {
        let mut candidate = None;
        let mut found = false;
        for record in self
            .string_values
            .iter()
            .filter(|record| record.name == PRINCIPAL_UNIT_NAME)
        {
            found = true;
            let system = match &record.payload {
                StringPayload::Scalar {
                    value: StringValue::Utf8 { text },
                } if text == MILLIMETER_NEWTON_SECOND => {
                    PrincipalUnitSystem::MillimeterNewtonSecond
                }
                StringPayload::Scalar {
                    value: StringValue::Utf8 { text },
                } if text == INCH_POUND_MASS_SECOND => PrincipalUnitSystem::InchPoundMassSecond,
                _ => return None,
            };
            if candidate.is_some_and(|existing| existing != system) {
                return None;
            }
            candidate = Some(system);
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
                .unique_text_scalar(first.offset, "name")
                .is_none_or(str::is_empty)
        {
            return None;
        }
        let factor = self.unique_real_scalar(first.offset, "factor")?;
        let scale_mm = factor * LEGACY_INCH_TO_MM;
        cadmpeg_ir::scalar::PositiveReal::new(scale_mm).map(PrincipalUnitSystem::LegacyLengthScale)
    }

    pub(crate) fn unique_integer_scalar(&self, parent: usize, name: &str) -> Option<i32> {
        unique_scalar(&self.integer_values.rows, parent, name).copied()
    }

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

    pub(crate) fn unique_real_scalar(&self, parent: usize, name: &str) -> Option<f64> {
        unique_scalar(&self.real_values.rows, parent, name).map(|value| value.value())
    }

    fn unique_text_scalar<'a>(&'a self, parent: usize, name: &str) -> Option<&'a str> {
        let mut matches = self
            .string_values
            .iter()
            .filter(|record| record.parent == Some(parent) && record.name == name);
        let record = matches.next()?;
        matches.next().is_none().then_some(())?;
        match &record.payload {
            StringPayload::Scalar { value } => value.text(),
            StringPayload::Array { .. } => None,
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

fn is_compact_real(bytes: &[u8]) -> bool {
    compact_real_bits(bytes).is_some()
}

fn is_signed_integer(bytes: &[u8]) -> bool {
    signed_integer(bytes).is_some()
}

fn is_unsigned_integer(bytes: &[u8]) -> bool {
    unsigned_integer(bytes).is_some()
}

fn parse_decimal<T: std::str::FromStr>(bytes: &[u8], allow_sign: bool) -> Option<T> {
    let text = std::str::from_utf8(bytes).ok()?;
    let digits = if allow_sign {
        text.strip_prefix('-').unwrap_or(text)
    } else {
        text
    };
    is_decimal_digits(digits).then_some(())?;
    text.parse().ok()
}

fn signed_integer(bytes: &[u8]) -> Option<i32> {
    parse_decimal(bytes, true)
}

fn unsigned_integer(bytes: &[u8]) -> Option<u32> {
    parse_decimal(bytes, false)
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
    fn declaration_of(&self, value: &AttributeValue) -> &AttributeDeclaration {
        &self.declarations[value.declaration]
    }

    fn attribute_at(&self, offset: usize) -> Option<u32> {
        self.values
            .binary_search_by_key(&offset, |value| value.offset)
            .ok()
            .map(|index| self.values[index].attribute_id)
    }
}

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

fn object_records(data: &[u8], scopes: &[Scope]) -> Vec<ObjectRecord> {
    let mut records = Vec::new();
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
                ObjectPayload::Array {
                    dimensions,
                    elements,
                }
            } else {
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
    records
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

fn string_records(data: &[u8], scopes: &[Scope]) -> (Vec<StringRecord>, Vec<usize>) {
    let mut records = Vec::new();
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
                        values.push(Err(continuation.clone()));
                    } else {
                        values.push(Ok(string_value(&data[child.payload.clone()])));
                    }
                }
                StringPayload::Array {
                    dimensions,
                    values,
                    continuation: value.continuation.clone(),
                }
            } else {
                if value.continuation.is_some() {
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
    (records, unread_scalars)
}

struct ScalarGrammar<T> {
    read: fn(&[u8]) -> Option<T>,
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
                let header_only = elements_read && value.continuation.is_none() && runs.is_empty();
                let payload = if !elements_read {
                    Err(RowFault::Unread)
                } else if header_only {
                    Ok(NumericPayload::Empty { dimensions })
                } else {
                    numeric_array::NumericArray::try_new(dimensions, runs)
                        .map(NumericPayload::Array)
                };
                let payload = match payload {
                    Ok(payload) => payload,
                    Err(fault) => {
                        unresolved.push(row(fault));
                        index = next_index;
                        continue;
                    }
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
    let mut orphaned_continuation_count = 0usize;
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
            } else {
                orphaned_continuation_count += 1;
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
        unresolved_value_count: candidate_count - candidates.len() + orphaned_continuation_count,
        values: candidates,
        conflicting_declaration_count: conflicting_ids.len(),
    })
}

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
    let objects = object_records(data, &scopes);
    let (mut string_values, unread_string_scalars) = string_records(data, &scopes);
    let mut type_3_values =
        scalar_string_records(data, &scopes, ValueKind::TYPE3, NullToken::RepresentsNull);
    let mut type_4_values =
        scalar_string_records(data, &scopes, ValueKind::TYPE4, NullToken::RepresentsBytes);
    euc_jp::decode(
        string_values
            .iter_mut()
            .flat_map(|record| record.payload.values_mut())
            .chain(
                type_3_values
                    .rows
                    .iter_mut()
                    .map(|record| &mut record.payload),
            )
            .chain(
                type_4_values
                    .rows
                    .iter_mut()
                    .map(|record| &mut record.payload),
            ),
    );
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
        string_values,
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

struct RecordFields<'a> {
    id: SerializedOffsetId,
    name: &'a str,
    attribute_id: u32,
    scope_offset: usize,
    parent: Option<usize>,
    depth: u32,
    offset: usize,
}

impl RecordFields<'_> {
    fn serialize_with<S: Serializer, P: Serialize>(
        &self,
        serializer: S,
        struct_name: &'static str,
        payload: &P,
    ) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_struct(struct_name, 8)?;
        wire.serialize_field("id", &self.id)?;
        wire.serialize_field("attribute_id", &self.attribute_id)?;
        wire.serialize_field("depth", &self.depth)?;
        wire.serialize_field("name", self.name)?;
        wire.serialize_field("offset", &self.offset)?;
        wire.serialize_field("parent", &self.parent.map(serialized_object_node_id))?;
        wire.serialize_field("payload", payload)?;
        wire.serialize_field("scope_offset", &self.scope_offset)?;
        wire.end()
    }
}

impl<K: LegacyCode> Serialize for ValueRecord<K>
where
    K::Payload: Serialize,
{
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RecordFields {
            id: self.id(),
            name: &self.name,
            attribute_id: self.attribute_id,
            scope_offset: self.scope_offset,
            parent: self.parent,
            depth: self.depth,
            offset: self.offset,
        }
        .serialize_with(serializer, "ValueRecord", &self.payload)
    }
}

impl ObjectRecord {
    pub(crate) fn id(&self) -> SerializedOffsetId {
        serialized_object_node_id(self.offset)
    }
}

impl Serialize for ObjectRecord {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RecordFields {
            id: self.id(),
            name: &self.name,
            attribute_id: self.attribute_id,
            scope_offset: self.scope_offset,
            parent: self.parent,
            depth: self.depth,
            offset: self.offset,
        }
        .serialize_with(serializer, "ObjectRecord", &self.payload)
    }
}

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

fn declaration_code<K: LegacyCode>(_kind: ValueKind<K>) -> LegacyTypeCode {
    K::CODE
}

impl ValueKind<IntegerCode> {
    const INTEGER: Self = Self::KIND;
}

impl ValueKind<RealCode> {
    const REAL: Self = Self::KIND;
}

impl ValueKind<Type6Code> {
    const TYPE6: Self = Self::KIND;
}

impl ValueKind<Type5Code> {
    const TYPE5: Self = Self::KIND;
}

impl ValueKind<Type7Code> {
    const TYPE7: Self = Self::KIND;
}

impl ValueKind<Type9Code> {
    const TYPE9: Self = Self::KIND;
}

impl ValueKind<Type11Code> {
    const TYPE11: Self = Self::KIND;
}

impl ValueKind<Type3Code> {
    const TYPE3: Self = Self::KIND;
}

impl ValueKind<Type4Code> {
    const TYPE4: Self = Self::KIND;
}

#[cfg(test)]
mod tests;
