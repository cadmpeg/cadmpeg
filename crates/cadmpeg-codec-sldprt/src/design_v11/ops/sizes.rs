// SPDX-License-Identifier: Apache-2.0
//! The sizes that the dimensions of a record hold.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::Reader;
use crate::history::literals::{
    dimension_display, parse_angle_rad, parse_dimension_display_length, parse_length_mm,
    DimensionText,
};
use crate::records::FeatureContent;
use cadmpeg_core::convert::{f64_from_i64, truncate_f64_to_i64};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

pub(super) const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);
pub(super) const ANGLE: ValueKind = ValueKind::Quantity(Quantity::ANGLE);
pub(super) const REAL: ValueKind = ValueKind::Quantity(Quantity::REAL);

#[derive(Debug, Clone, PartialEq)]
enum Held {
    Kind(ValueKind, Option<f64>),
    Number(f64),
    Expression,
}

pub(super) struct Value<Q>(pub(super) Option<Q>);

impl Held {
    fn of(text: &str) -> Self {
        if let Some(angle) = parse_angle_rad(text) {
            Self::Kind(ANGLE, Some(angle.get()))
        } else if let Some(length) = if dimension_display(text).is_some() {
            parse_dimension_display_length(text)
        } else {
            parse_length_mm(DimensionText::of(text).number)
        } {
            Self::Kind(LENGTH, Some(length.get()))
        } else {
            let number = text.trim().parse().ok();
            number.map_or(Self::Expression, Self::Number)
        }
    }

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

    pub(super) fn holds(&self, name: &str, kind: &ValueKind) -> bool {
        self.held(name)
            .is_some_and(|held| held != Held::Expression && held.of_kind(kind).is_some())
    }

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

    pub(super) fn named_size<Q>(
        &mut self,
        name: &str,
        kind: &ValueKind,
        of: impl Fn(f64) -> Option<Q>,
    ) -> Option<Dimension<Q>> {
        let Value(value) = self.value(name, kind, of)?;
        self.bind(name, kind, value)
    }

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

    /// Each dimension of the record as an option that has the name of the
    /// dimension. A number without a unit stays a number. A dimension whose
    /// kind or value is not known has no option.
    pub(super) fn kept_dimensions(&mut self) -> Vec<(CodecName, NativeOption)> {
        const REAL: ValueKind = ValueKind::Quantity(Quantity::REAL);
        // A dimension of a sketch that the object holds is no operand of the feature.
        let (feature, entries) = (&self.feature.id, self.context.entries);
        let names = self.record.parameters.keys().filter(|name| {
            let own = entries.owned(feature, name.as_str());
            !own.is_some_and(|own| entries.repeats(own))
        });
        let names = names.map(ToString::to_string).collect::<Vec<_>>();
        let kept = names.iter().filter_map(|name| match self.held(name)? {
            Held::Kind(kind, _) if kind == ANGLE => {
                self.kept(name, &ANGLE, Angle::new, NativeOption::Angle)
            }
            Held::Kind(kind, _) if kind == LENGTH => {
                self.kept(name, &LENGTH, Length::new, NativeOption::Length)
            }
            Held::Kind(ValueKind::Integer, _) => {
                let whole = |value| {
                    truncate_f64_to_i64(value).filter(|whole| f64_from_i64(*whole) == Some(value))
                };
                self.kept(name, &ValueKind::Integer, whole, NativeOption::Integer)
            }
            Held::Kind(REAL, _) | Held::Number(_) => {
                self.kept(name, &REAL, FiniteReal::new, NativeOption::Real)
            }
            Held::Kind(..) | Held::Expression => None,
        });
        kept.collect()
    }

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
        read.or_else(|| parse_dimension_display_length(&self.record.parameters[name]))
    }

    pub(super) fn size<Q>(
        &mut self,
        kind: &ValueKind,
        of: impl Fn(f64) -> Option<Q>,
        operand: &'static str,
    ) -> Option<Dimension<Q>> {
        let dimensions = self.dimensions();
        let name = match dimensions[..] {
            [name] => Some(name),
            _ => dimensions.into_iter().find(|name| *name == "D1"),
        };
        let size = name.and_then(|name| self.named_size(name, kind, of));
        if size.is_none() {
            self.unread(operand);
        }
        size
    }
}
