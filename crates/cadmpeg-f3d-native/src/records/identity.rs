// SPDX-License-Identifier: Apache-2.0
//! Record primitives every design-record family states: entity identity, located values, counted runs and the shared affine transform.

use crate::bytes::{local_reference_len, local_reference_target, reference_run, take_reference};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;
use serde::{Deserialize, Deserializer, Serialize};
pub(super) const IDENTITY_MATRIX: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// A secondary selection identity and its optional curve identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DesignSecondaryIdentity<Id> {
    #[serde(rename = "secondary_identity")]
    pub identity: Id,
    #[serde(
        rename = "curve_secondary_identity",
        skip_serializing_if = "Option::is_none"
    )]
    pub curve_identity: Option<Id>,
}

pub(super) fn paired_optional<A, B>(
    first: Option<A>,
    second: Option<B>,
    err: impl FnOnce() -> String,
) -> Result<Option<(A, Option<B>)>, String> {
    match (first, second) {
        (Some(first), second) => Ok(Some((first, second))),
        (None, None) => Ok(None),
        (None, Some(_)) => Err(err()),
    }
}

pub(super) fn parse_u64_suffix(text: &str, sep: char, err: &'static str) -> Result<u64, String> {
    text.rsplit_once(sep)
        .and_then(|(_, suffix)| suffix.parse::<u64>().ok())
        .ok_or_else(|| err.to_owned())
}

pub(super) fn validate_display_name(name: &str) -> bool {
    let units = name.encode_utf16().count();
    !name.trim().is_empty() && (1..=256).contains(&units) && !name.chars().any(char::is_control)
}

impl<Id> DesignSecondaryIdentity<Id> {
    pub(super) fn from_wire(
        identity: Option<Id>,
        curve_identity: Option<Id>,
    ) -> Result<Option<Self>, String> {
        paired_optional(identity, curve_identity, || {
            "curve_secondary_identity requires secondary_identity".into()
        })
        .map(|pair| {
            pair.map(|(identity, curve_identity)| Self {
                identity,
                curve_identity,
            })
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignEntityId {
    text: String,
    suffix: u64,
}

impl TryFrom<String> for DesignEntityId {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let suffix = parse_u64_suffix(&value, '_', "entity_id requires a decimal u64 suffix")?;
        Ok(Self {
            text: value,
            suffix,
        })
    }
}

impl DesignEntityId {
    pub fn from_parts(prefix: &str, suffix: u64) -> Self {
        Self {
            text: format!("{prefix}_{suffix}"),
            suffix,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn into_string(self) -> String {
        self.text
    }

    pub fn suffix(&self) -> u64 {
        self.suffix
    }
}

/// A source value and the byte offset of its encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Located<T, O = u64> {
    pub value: T,
    pub offset: O,
}

/// The records that a [`reference_run`] names, and where it stores their indices.
pub fn located_references(view: &mut View<'_>, typed: bool) -> Option<Vec<Located<u32>>> {
    let first = view.position().checked_add(size_of::<u32>())?;
    let width = local_reference_len(typed);
    reference_run(view, typed)?
        .chunks_exact(width)
        .enumerate()
        .map(|(ordinal, entry)| {
            Some(Located {
                value: local_reference_target(entry, 0, typed)?,
                offset: u64_from_index(first + ordinal * width + 1),
            })
        })
        .collect()
}

/// The [`located_references`] whose count is at `at`, and the position after them.
pub fn located_references_at(
    bytes: &[u8],
    at: usize,
    typed: bool,
) -> Option<(Vec<Located<u32>>, usize)> {
    let mut view = View::over_retained(bytes);
    view.seek(at)?;
    let references = located_references(&mut view, typed)?;
    Some((references, view.position()))
}

impl<T, O> Located<T, O> {
    pub(super) fn from_wire(
        value: Option<T>,
        offset: Option<O>,
        field: &str,
    ) -> Result<Option<Self>, String> {
        match (value, offset) {
            (None, None) => Ok(None),
            (Some(value), Some(offset)) => Ok(Some(Self { value, offset })),
            _ => Err(format!("{field} and {field}_offset must occur together")),
        }
    }
}

impl<T> Located<T> {
    /// Read one value of `view` with `read`, and keep its offset.
    pub fn read<'a>(
        view: &mut View<'a>,
        read: impl FnOnce(&mut View<'a>) -> Option<T>,
    ) -> Option<Self> {
        let offset = u64_from_index(view.position());
        Some(Self {
            offset,
            value: read(view)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ReferenceRunData<T, O> {
    Unlocated(Vec<T>),
    Located(Vec<Located<T, O>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceRun<T, O = u64>(ReferenceRunData<T, O>);

impl<T, O> ReferenceRun<T, O> {
    pub fn unlocated(values: Vec<T>) -> Self {
        if values.is_empty() {
            Self(ReferenceRunData::Located(Vec::new()))
        } else {
            Self(ReferenceRunData::Unlocated(values))
        }
    }

    pub fn located(rows: Vec<Located<T, O>>) -> Self {
        Self(ReferenceRunData::Located(rows))
    }

    pub fn located_rows(&self) -> Option<&[Located<T, O>]> {
        match &self.0 {
            ReferenceRunData::Located(rows) => Some(rows),
            ReferenceRunData::Unlocated(_) => None,
        }
    }

    pub fn values(&self) -> impl ExactSizeIterator<Item = &T> + DoubleEndedIterator + Clone {
        (0..self.len()).map(|index| match &self.0 {
            ReferenceRunData::Unlocated(values) => &values[index],
            ReferenceRunData::Located(values) => &values[index].value,
        })
    }

    pub fn values_in(
        &self,
        range: std::ops::Range<usize>,
    ) -> Option<impl ExactSizeIterator<Item = &T> + DoubleEndedIterator + Clone> {
        if range.start > range.end || range.end > self.len() {
            return None;
        }
        Some(
            self.values()
                .skip(range.start)
                .take(range.end - range.start),
        )
    }

    pub fn values_array<const N: usize>(&self) -> Option<[&T; N]> {
        match &self.0 {
            ReferenceRunData::Unlocated(values) => {
                let values: &[T; N] = values.as_slice().try_into().ok()?;
                Some(values.each_ref())
            }
            ReferenceRunData::Located(values) => {
                let values: &[Located<T, O>; N] = values.as_slice().try_into().ok()?;
                Some(values.each_ref().map(|row| &row.value))
            }
        }
    }

    pub fn offsets(&self) -> impl ExactSizeIterator<Item = &O> + DoubleEndedIterator + Clone {
        let rows: &[Located<T, O>] = match &self.0 {
            ReferenceRunData::Unlocated(_) => &[],
            ReferenceRunData::Located(rows) => rows,
        };
        rows.iter().map(|row| &row.offset)
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut T> {
        let (unlocated, located): (&mut [T], &mut [Located<T, O>]) = match &mut self.0 {
            ReferenceRunData::Unlocated(values) => (values, &mut []),
            ReferenceRunData::Located(values) => (&mut [], values),
        };
        unlocated
            .iter_mut()
            .chain(located.iter_mut().map(|row| &mut row.value))
    }

    pub fn len(&self) -> usize {
        match &self.0 {
            ReferenceRunData::Unlocated(values) => values.len(),
            ReferenceRunData::Located(values) => values.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        match &self.0 {
            ReferenceRunData::Unlocated(values) => values.is_empty(),
            ReferenceRunData::Located(values) => values.is_empty(),
        }
    }

    pub fn from_columns(values: Vec<T>, offsets: Vec<O>, field: &str) -> Result<Self, String> {
        if offsets.is_empty() {
            return Ok(Self::unlocated(values));
        }
        if values.len() != offsets.len() {
            return Err(format!(
                "{field} offsets must be absent or match every value"
            ));
        }
        Ok(Self::located(
            values
                .into_iter()
                .zip(offsets)
                .map(|(value, offset)| Located { value, offset })
                .collect(),
        ))
    }

    #[cfg(test)]
    pub(super) fn into_wire(self) -> (Vec<T>, Vec<O>) {
        match self.0 {
            ReferenceRunData::Unlocated(values) => (values, Vec::new()),
            ReferenceRunData::Located(values) => values
                .into_iter()
                .map(|row| (row.value, row.offset))
                .unzip(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NonEmptyVec<T>(Vec<T>);

impl<T> NonEmptyVec<T> {
    pub(super) fn new(items: Vec<T>) -> Option<Self> {
        (!items.is_empty()).then_some(Self(items))
    }

    pub(super) fn as_slice(&self) -> &[T] {
        &self.0
    }

    #[cfg(test)]
    pub(super) fn into_vec(self) -> Vec<T> {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NonEmptyByteSpan {
    start: u64,
    end: u64,
}

impl NonEmptyByteSpan {
    pub fn new(start: u64, end: u64) -> Option<Self> {
        if start >= end {
            return None;
        }
        Some(Self { start, end })
    }

    pub fn start(&self) -> u64 {
        self.start
    }

    pub fn end(&self) -> u64 {
        self.end
    }

    pub(super) fn byte_len(&self) -> u64 {
        self.end - self.start
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedValue<T> {
    pub value: T,
    pub offset: u64,
}

impl<T> RecordedValue<T> {
    pub(super) fn from_wire(
        value: Option<T>,
        offset: Option<u64>,
        field: &str,
    ) -> Result<Option<Self>, String> {
        match (value, offset) {
            (None, None) => Ok(None),
            (Some(value), Some(offset)) => Ok(Some(Self { value, offset })),
            (Some(_), None) => Err(format!("{field} requires {field}_offset")),
            (None, Some(_)) => Err(format!("{field}_offset requires {field}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaybeRecordedValue<T> {
    Located(RecordedValue<T>),
    Unlocated(T),
}

impl<T: Copy> MaybeRecordedValue<T> {
    pub(super) fn value(&self) -> T {
        match self {
            Self::Located(recorded) => recorded.value,
            Self::Unlocated(value) => *value,
        }
    }

    pub(super) fn offset(&self) -> Option<u64> {
        match self {
            Self::Located(recorded) => Some(recorded.offset),
            Self::Unlocated(_) => None,
        }
    }

    pub(super) fn from_wire(
        value: Option<T>,
        offset: Option<u64>,
        field: &str,
    ) -> Result<Option<Self>, String> {
        paired_optional(value, offset, || format!("{field}_offset requires {field}")).map(|pair| {
            pair.map(|(value, offset)| match offset {
                Some(offset) => Self::Located(RecordedValue { value, offset }),
                None => Self::Unlocated(value),
            })
        })
    }
}

#[cfg(test)]
#[allow(clippy::ref_option)]
pub(super) fn serialize_absent_u64_offset<S: serde::Serializer>(
    value: &Option<u64>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_u64(value.unwrap_or(0))
}

pub(super) fn deserialize_absent_u64_offset<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u64>, D::Error> {
    let offset = u64::deserialize(deserializer)?;
    Ok((offset != 0).then_some(offset))
}

/// The largest translation, in centimetres, of a pose in a chain of component
/// placements. Below it the millimetre value and each product of the chain are
/// finite.
const LARGEST_CHAINED_TRANSLATION: f64 = 1.0e150;

/// Whether a pose in centimetres can stand in a chain of component placements.
pub fn is_chainable(rows: &[[f64; 4]; 4]) -> bool {
    rows.iter()
        .all(|row| row[3].abs() <= LARGEST_CHAINED_TRANSLATION)
}

/// The largest deviation of a stored placement from a rigid one.
pub(super) const EPS_PLACEMENT_RIGID: f64 = 1.0e-8;

/// A finite, invertible row-major affine placement.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[[f64; 4]; 4]", into = "[[f64; 4]; 4]")]
pub(super) struct DesignAffineTransform([[f64; 4]; 4]);

impl DesignAffineTransform {
    pub(super) const IDENTITY: Self = Self(IDENTITY_MATRIX);
    pub(super) fn rows(self) -> [[f64; 4]; 4] {
        self.0
    }

    /// The placement that `rows` state, and its map.
    pub(super) fn with_map(rows: [[f64; 4]; 4]) -> Result<(Self, Transform), String> {
        Transform::from_matrix(rows)
            .filter(|map| map.orientation().is_some())
            .map(|map| (Self(rows), map))
            .ok_or_else(|| "transform must be finite, affine and invertible".into())
    }

    /// The placement with another translation.
    pub(super) fn with_translation(self, translation: [FiniteReal; 3]) -> Self {
        let mut rows = self.0;
        for (row, value) in rows.iter_mut().zip(translation) {
            row[3] = value.get();
        }
        Self(rows)
    }

    pub(super) fn try_from_checked(
        rows: [[f64; 4]; 4],
        admit: impl FnOnce(Transform) -> bool,
        message: &'static str,
    ) -> Result<Self, &'static str> {
        let map = Transform::from_matrix(rows).ok_or(message)?;
        if !admit(map) {
            return Err(message);
        }
        Ok(Self(rows))
    }

    pub(super) fn chained(self) -> Result<Self, String> {
        is_chainable(&self.0)
            .then_some(self)
            .ok_or_else(|| "transform must have a translation of at most 1e150 cm".into())
    }
}

/// Whether `rows` equals the 4x4 identity matrix bit for bit.
pub(super) fn is_identity_rows(rows: &[[f64; 4]; 4]) -> bool {
    rows.iter()
        .flatten()
        .zip(IDENTITY_MATRIX.iter().flatten())
        .all(|(value, identity)| value.to_bits() == identity.to_bits())
}

/// Refuses a transform that has no stored matrix and is not the identity, bit
/// by bit.
pub(super) fn require_identity_rows(rows: &[[f64; 4]; 4]) -> Result<(), String> {
    is_identity_rows(rows)
        .then_some(())
        .ok_or_else(|| "transform must be identity when transform_offset is absent".into())
}

impl TryFrom<[[f64; 4]; 4]> for DesignAffineTransform {
    type Error = String;
    fn try_from(rows: [[f64; 4]; 4]) -> Result<Self, Self::Error> {
        Self::with_map(rows).map(|(placement, _)| placement)
    }
}

impl From<DesignAffineTransform> for [[f64; 4]; 4] {
    fn from(value: DesignAffineTransform) -> Self {
        value.0
    }
}

impl std::ops::Deref for DesignAffineTransform {
    type Target = [[f64; 4]; 4];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct NativeRecordId {
    text: String,
    stream_end: usize,
}

impl NativeRecordId {
    pub(super) fn try_new(
        text: String,
        kind: &str,
        key: impl std::fmt::Display,
    ) -> Result<Self, String> {
        struct MatchText<'a>(&'a str);
        impl std::fmt::Write for MatchText<'_> {
            fn write_str(&mut self, value: &str) -> std::fmt::Result {
                self.0 = self.0.strip_prefix(value).ok_or(std::fmt::Error)?;
                Ok(())
            }
        }
        let stream = crate::ids::native_stream(&text).ok_or("id must contain a native stream")?;
        let expected_key = text
            .strip_prefix(stream)
            .and_then(|suffix| suffix.strip_prefix(':'))
            .and_then(|suffix| suffix.strip_prefix(kind))
            .and_then(|suffix| suffix.strip_prefix('#'));
        let valid = expected_key.is_some_and(|expected_key| {
            let mut comparison = MatchText(expected_key);
            std::fmt::Write::write_fmt(&mut comparison, format_args!("{key}")).is_ok()
                && comparison.0.is_empty()
        });
        if !valid {
            return Err(format!("id must identify {kind} at {key}"));
        }
        let stream_end = stream.len();
        Ok(Self { text, stream_end })
    }
    pub(super) fn try_f3d_new(
        text: String,
        kind: &str,
        key: impl std::fmt::Display,
    ) -> Result<Self, String> {
        let id = Self::try_new(text, kind, key)?;
        id.require_f3d_scope()?;
        Ok(id)
    }

    fn require_f3d_scope(&self) -> Result<(), String> {
        let scope = self
            .stream()
            .strip_prefix("f3d:")
            .ok_or("id must use the F3D native scheme")?;
        if scope.is_empty()
            || scope.chars().any(|character| {
                character.is_whitespace()
                    || character.is_control()
                    || matches!(character, ':' | '#')
            })
        {
            return Err("id must contain an escaped nonempty native scope".into());
        }
        Ok(())
    }
    pub(super) fn text(&self) -> &String {
        &self.text
    }

    pub(super) fn into_string(self) -> String {
        self.text
    }

    pub(super) fn stream(&self) -> &str {
        &self.text[..self.stream_end]
    }
}

/// A serialized Design reference together with its byte offset in the stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    try_from = "EncodedDesignReferenceWire",
    into = "EncodedDesignReferenceWire"
)]
pub struct EncodedDesignReference {
    pub offset: u64,
    encoding: NativeBytes<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EncodedDesignReferenceWire {
    offset: u64,
    encoding: NativeBytes<Vec<u8>>,
}

impl EncodedDesignReference {
    pub fn null() -> Self {
        Self {
            offset: 0,
            encoding: vec![0].into(),
        }
    }

    pub fn new(offset: u64, encoding: Vec<u8>) -> Result<Self, String> {
        let mut cursor = 0;
        if take_reference(&encoding, &mut cursor).is_none() || cursor != encoding.len() {
            return Err("encoded reference requires one complete Design reference".into());
        }
        Ok(Self {
            offset,
            encoding: encoding.into(),
        })
    }

    pub fn is_null(&self) -> bool {
        self.encoding.as_slice() == [0]
    }

    pub fn local_target(&self) -> Option<u64> {
        take_reference(&self.encoding, &mut 0)?
            .local()
            .map(|value| value.0)
    }

    pub fn target(&self) -> Option<u64> {
        take_reference(self.encoding.as_ref(), &mut 0).and_then(|reference| reference.target())
    }

    pub(super) fn byte_len(&self) -> u64 {
        u64_from_index(self.encoding.len())
    }

    pub(super) fn end(&self) -> Option<u64> {
        self.offset.checked_add(self.byte_len())
    }
}

impl TryFrom<EncodedDesignReferenceWire> for EncodedDesignReference {
    type Error = String;
    fn try_from(value: EncodedDesignReferenceWire) -> Result<Self, Self::Error> {
        Self::new(value.offset, value.encoding.into_inner())
    }
}

impl From<EncodedDesignReference> for EncodedDesignReferenceWire {
    fn from(value: EncodedDesignReference) -> Self {
        Self {
            offset: value.offset,
            encoding: value.encoding,
        }
    }
}
