// SPDX-License-Identifier: Apache-2.0
//! The sizes that the dimensions of a record hold.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::Reader;
use crate::history::literals::{parse_angle_rad, parse_dimension_length_mm, parse_length_mm};
use crate::records::FeatureContent;
use cadmpeg_ir::scalar::Length;

pub(super) const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);
pub(super) const ANGLE: ValueKind = ValueKind::Quantity(Quantity::ANGLE);
pub(super) const REAL: ValueKind = ValueKind::Quantity(Quantity::REAL);

/// What a dimension holds before an operand binds it.
#[derive(Debug, Clone, PartialEq)]
enum Held {
    /// A value of a kind that a record or the text states, where it is read.
    Kind(ValueKind, Option<f64>),
    /// A number of no stated unit.
    Number(f64),
    /// An expression of no stated kind.
    Expression,
}

/// A value that a dimension holds, where it is read.
pub(super) struct Value<Q>(pub(super) Option<Q>);

impl Held {
    /// What `text` holds.
    fn of(text: &str) -> Self {
        if let Some(angle) = parse_angle_rad(text) {
            Self::Kind(ANGLE, Some(angle.get()))
        } else if let Some(length) = parse_length_mm(text) {
            Self::Kind(LENGTH, Some(length.get()))
        } else {
            let number = text.trim().parse().ok();
            number.map_or(Self::Expression, Self::Number)
        }
    }

    /// The value as one of `kind`, where the dimension can hold that.
    fn of_kind(&self, kind: &ValueKind) -> Option<Value<f64>> {
        match (self, kind) {
            (Self::Kind(own, value), kind) if own == kind => Some(Value(*value)),
            (Self::Kind(ValueKind::Integer, value), ValueKind::Quantity(Quantity::REAL))
            | (Self::Kind(ValueKind::Quantity(Quantity::REAL), value), ValueKind::Integer) => {
                Some(Value(*value))
            }
            (Self::Number(number), kind) if *kind != ANGLE => Some(Value(Some(*number))),
            (Self::Expression, _) => Some(Value(None)),
            _ => None,
        }
    }
}

impl<'a> Reader<'a> {
    /// The dimensions of the record, in the order the record lists them.
    pub(super) fn dimensions(&self) -> Vec<&'a str> {
        let record = self.record;
        record
            .content
            .iter()
            .filter_map(|content| match content {
                FeatureContent::Dimension(name) => Some(name.as_str()),
                FeatureContent::Feature(_) | FeatureContent::Text(_) => None,
            })
            .filter(|name| record.parameters.contains_key(*name))
            .collect()
    }

    /// What the dimension `name` holds: what its parameter does, else its
    /// text.
    fn held(&self, name: &str) -> Option<Held> {
        let text = self.record.parameters.get(name);
        let entries = self.context.entries;
        let read = entries
            .owned(&self.feature.id, name)
            .and_then(|parameter| entries.held(parameter));
        match (read, text) {
            (Some((ValueKind::Native(_), _)) | None, Some(text)) => Some(Held::of(text)),
            (Some((ValueKind::Native(_), Some(value))), None) => Some(Held::Number(*value)),
            (Some((kind, value)), _) => Some(Held::Kind(kind.clone(), *value)),
            (None, None) => None,
        }
    }

    /// Whether the dimension `name` is known to hold a value of `kind`.
    pub(super) fn holds(&self, name: &str, kind: &ValueKind) -> bool {
        self.held(name)
            .is_some_and(|held| held != Held::Expression && held.of_kind(kind).is_some())
    }

    /// The dimension `name` as a value of `kind`, where it can hold one that
    /// `of` admits, with that value where it is read.
    pub(super) fn value<Q>(
        &self,
        name: &str,
        kind: &ValueKind,
        of: impl Fn(f64) -> Option<Q>,
    ) -> Option<Value<Q>> {
        Some(Value(match self.held(name)?.of_kind(kind)?.0 {
            Some(value) => Some(of(value)?),
            None => None,
        }))
    }

    /// The operand that the dimension `name` holds: its parameter, else
    /// `value`.
    pub(super) fn bind<Q>(
        &mut self,
        name: &str,
        kind: &ValueKind,
        value: Option<Q>,
    ) -> Option<Dimension<Q>> {
        match self.context.entries.owned(&self.feature.id, name) {
            Some(parameter) => {
                self.out.bound.push((parameter.clone(), kind.clone()));
                Some(Dimension::Parameter(parameter.clone()))
            }
            None => value.map(Dimension::Literal),
        }
    }

    /// The operand that the dimension `name` of the record holds, where it
    /// can hold a value of `kind` that `of` admits.
    pub(super) fn named_size<Q>(
        &mut self,
        name: &str,
        kind: &ValueKind,
        of: impl Fn(f64) -> Option<Q>,
    ) -> Option<Dimension<Q>> {
        let Value(value) = self.value(name, kind, of)?;
        self.bind(name, kind, value)
    }

    /// The native option that keeps the dimension `name` of the record, which
    /// no neutral operand of the operation holds.
    pub(super) fn kept<Q>(
        &mut self,
        name: &str,
        kind: &ValueKind,
        of: impl Fn(f64) -> Option<Q>,
        option: impl Fn(Dimension<Q>) -> NativeOption,
    ) -> Option<(CodecName, NativeOption)> {
        let key = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name)?;
        Some((key, option(self.named_size(name, kind, of)?)))
    }

    /// The length that `operand` of the feature holds, where it is read, else
    /// the one that its text shows.
    pub(super) fn amount(&self, operand: &Dimension<Length>) -> Option<Length> {
        let parameter = match operand {
            Dimension::Literal(value) => return Some(*value),
            Dimension::Parameter(parameter) => parameter,
            Dimension::Negated(_) => return None,
        };
        let name = self.record.parameters.keys().find(|name| {
            self.context.entries.owned(&self.feature.id, name.as_str()) == Some(parameter)
        })?;
        let Value(read) = self.value(name.as_str(), &LENGTH, Length::new)?;
        read.or_else(|| parse_dimension_length_mm(&self.record.parameters[name]))
    }

    /// The dimension `D1` of the record, or its one dimension.
    pub(super) fn size_name(&self) -> Option<&'a str> {
        let dimensions = self.dimensions();
        match dimensions[..] {
            [name] => Some(name),
            _ => dimensions.into_iter().find(|name| *name == "D1"),
        }
    }

    /// The operand that the dimension `D1` of the record holds, or its one
    /// dimension.
    pub(super) fn size<Q>(
        &mut self,
        kind: &ValueKind,
        of: impl Fn(f64) -> Option<Q>,
        operand: &'static str,
    ) -> Option<Dimension<Q>> {
        let size = self
            .size_name()
            .and_then(|name| self.named_size(name, kind, of));
        if size.is_none() {
            self.unread(operand);
        }
        size
    }
}
