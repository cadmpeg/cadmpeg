// SPDX-License-Identifier: Apache-2.0
//! Dimensions from the lower and upper values that a source states.

use super::{PmiDimension, PmiDimensionKind, PmiQuantity, PmiValue};
use crate::design::dimension::Dimension;
use crate::design::names::CodecName;
use crate::design::options::NativeOption;
use crate::design::parameter::{DeviationPair, Deviations, Tolerance};
use crate::ids::CodecId;

/// The lower and the upper value that a source states for one dimension.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StatedTolerance {
    /// Each limit less the nominal.
    Deviations {
        /// The value in the lower place.
        lower: PmiValue,
        /// The value in the upper place.
        upper: PmiValue,
    },
    /// The least and the greatest permitted value.
    Limits {
        /// The value in the lower place.
        lower: PmiValue,
        /// The value in the upper place.
        upper: PmiValue,
    },
}

impl StatedTolerance {
    /// The two values, the one in the lower place first.
    #[must_use]
    pub const fn values(self) -> [PmiValue; 2] {
        match self {
            Self::Deviations { lower, upper } | Self::Limits { lower, upper } => [lower, upper],
        }
    }

    /// The two values as native options of `codec`, for a pair that no
    /// tolerance holds. The names are `lower_deviation` and `upper_deviation`,
    /// or `lower_limit` and `upper_limit`.
    pub fn options(self, codec: &CodecId) -> impl Iterator<Item = (CodecName, NativeOption)> + '_ {
        let names = match self {
            Self::Deviations { .. } => ["lower_deviation", "upper_deviation"],
            Self::Limits { .. } => ["lower_limit", "upper_limit"],
        };
        names
            .into_iter()
            .zip(self.values())
            .filter_map(move |(name, value)| {
                Some((CodecName::new(codec, name)?, NativeOption::measured(value)))
            })
    }

    /// Refuse values whose quantities differ from each other or from the
    /// quantity `expected` of the dimension, and exchanged limits.
    ///
    /// # Errors
    ///
    /// Returns the reason that the values cannot tolerance the dimension.
    pub fn check(self, expected: Option<PmiQuantity>) -> Result<(), &'static str> {
        let [lower, upper] = self.values();
        if lower.quantity != upper.quantity {
            return Err("dimension tolerance quantities disagree");
        }
        if expected.is_some_and(|quantity| quantity != lower.quantity) {
            return Err("dimension tolerance quantity disagrees with its kind or nominal");
        }
        if matches!(self, Self::Limits { .. }) && lower.value.get() > upper.value.get() {
            return Err("dimension lower limit exceeds its upper limit");
        }
        Ok(())
    }

    /// The deviations about `nominal`, with an exchanged pair in order. `None`
    /// for two equal values, and for limits without a nominal: they state no
    /// tolerance.
    #[must_use]
    pub fn deviations(self, nominal: Option<PmiValue>) -> Option<Deviations> {
        let pair = match self {
            Self::Deviations { lower, upper } => DeviationPair::new(lower.value, upper.value),
            Self::Limits { lower, upper } => {
                DeviationPair::of_limits(nominal?.value, lower.value, upper.value)?
            }
        };
        match pair {
            DeviationPair::Ordered(deviations) | DeviationPair::Reversed(deviations) => {
                Some(deviations)
            }
            DeviationPair::Equal(_) => None,
        }
    }
}

impl PmiDimension {
    /// A dimension of `kind` with a literal nominal and the tolerance that
    /// `stated` gives. The dimension has no tolerance where `stated` gives no
    /// deviations; the caller keeps those two values.
    ///
    /// # Errors
    ///
    /// Returns the reason that the nominal or the stated values disagree with
    /// the kind or with each other.
    pub fn admit(
        kind: PmiDimensionKind,
        nominal: Option<PmiValue>,
        stated: Option<StatedTolerance>,
    ) -> Result<Self, &'static str> {
        let mut dimension = Self::new(kind);
        dimension.nominal = nominal.map(Dimension::Literal);
        if dimension.nominal_disagrees_with_kind() {
            return Err("dimension nominal quantity disagrees with its kind");
        }
        if let Some(stated) = stated {
            stated.check(dimension.quantity())?;
            dimension.tolerance = stated.deviations(nominal).map(Tolerance::Deviations);
        }
        Ok(dimension)
    }
}
