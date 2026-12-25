// SPDX-License-Identifier: Apache-2.0
//! Failure of one measurement step: an unavailable value, or a session
//! refusal that ends the measurement.

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::EvaluationFailure;

use crate::reason::UnavailableReason;
use crate::value::{Quantity, Unavailable};

pub(crate) type Measure<T> = Result<T, MeasureFailure>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MeasureFailure {
    /// The value is unavailable for a pinned reason.
    Unavailable {
        reason: UnavailableReason,
        entity: Option<String>,
        message: String,
    },
    /// The decode session refused. The measurement ends.
    Refusal(ResourceLimit),
}

impl MeasureFailure {
    pub(crate) fn unavailable(
        reason: UnavailableReason,
        entity: Option<&str>,
        message: impl Into<String>,
    ) -> Self {
        Self::Unavailable {
            reason,
            entity: entity.map(str::to_owned),
            message: message.into(),
        }
    }

    #[must_use]
    pub(crate) fn at(self, entity: &str) -> Self {
        match self {
            Self::Unavailable {
                reason,
                entity: None,
                message,
            } => Self::Unavailable {
                reason,
                entity: Some(entity.to_owned()),
                message,
            },
            other => other,
        }
    }

    pub(crate) fn from_codec(error: CodecError) -> Self {
        match error {
            CodecError::ResourceLimit(limit) => Self::Refusal(limit),
            other => Self::unavailable(
                UnavailableReason::EvaluationNoValue,
                None,
                format!("evaluation failed: {other}"),
            ),
        }
    }
}

impl<R> From<EvaluationFailure<R>> for MeasureFailure {
    fn from(failure: EvaluationFailure<R>) -> Self {
        match failure {
            EvaluationFailure::NoValue => Self::unavailable(
                UnavailableReason::EvaluationNoValue,
                None,
                "an evaluator has no value at a needed parameter",
            ),
            EvaluationFailure::NonFinite(_) => Self::unavailable(
                UnavailableReason::EvaluationNonFinite,
                None,
                "an evaluation left the finite range",
            ),
            EvaluationFailure::WorkExhausted => Self::unavailable(
                UnavailableReason::EvaluationWorkExhausted,
                None,
                "the work slice ran out",
            ),
            EvaluationFailure::ResourceLimit(limit) => Self::Refusal(limit),
        }
    }
}

impl From<ResourceLimit> for MeasureFailure {
    fn from(limit: ResourceLimit) -> Self {
        Self::Refusal(limit)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Missing {
    pub(crate) reason: UnavailableReason,
    pub(crate) entity: Option<String>,
    pub(crate) message: String,
}

pub(crate) type Outcome<T> = Result<T, Missing>;

impl Missing {
    pub(crate) fn quantity<T>(&self) -> Quantity<T> {
        Quantity::Unavailable(self.unavailable())
    }

    pub(crate) fn unavailable<T>(&self) -> Unavailable<T> {
        Unavailable::new(self.reason, self.entity.as_deref(), self.message.clone())
    }

    pub(crate) fn failure(&self) -> MeasureFailure {
        MeasureFailure::Unavailable {
            reason: self.reason,
            entity: self.entity.clone(),
            message: self.message.clone(),
        }
    }
}

impl From<Missing> for MeasureFailure {
    fn from(missing: Missing) -> Self {
        let Missing {
            reason,
            entity,
            message,
        } = missing;
        Self::Unavailable {
            reason,
            entity,
            message,
        }
    }
}

pub(crate) fn settle<T>(result: Measure<T>) -> Result<Outcome<T>, ResourceLimit> {
    match result {
        Ok(value) => Ok(Ok(value)),
        Err(MeasureFailure::Unavailable {
            reason,
            entity,
            message,
        }) => Ok(Err(Missing {
            reason,
            entity,
            message,
        })),
        Err(MeasureFailure::Refusal(limit)) => Err(limit),
    }
}

#[cfg(test)]
mod tests {
    use super::MeasureFailure;
    use crate::reason::UnavailableReason;
    use cadmpeg_ir::eval::EvaluationFailure;

    #[test]
    fn evaluation_failures_map_to_pinned_reasons_and_keep_refusals() {
        let cases = [
            (
                EvaluationFailure::<()>::NoValue,
                UnavailableReason::EvaluationNoValue,
            ),
            (
                EvaluationFailure::NonFinite(()),
                UnavailableReason::EvaluationNonFinite,
            ),
            (
                EvaluationFailure::WorkExhausted,
                UnavailableReason::EvaluationWorkExhausted,
            ),
        ];
        for (failure, expected) in cases {
            match MeasureFailure::from(failure) {
                MeasureFailure::Unavailable { reason, .. } => assert_eq!(reason, expected),
                MeasureFailure::Refusal(limit) => panic!("unexpected refusal {limit:?}"),
            }
        }
        let limit = cadmpeg_core::decode::ResourceLimit::budget_exceeded(
            cadmpeg_core::decode::ResourceDimension::RecursionDepth,
            1,
            1,
            1,
            "test",
        );
        assert_eq!(
            MeasureFailure::from(EvaluationFailure::<()>::ResourceLimit(limit)),
            MeasureFailure::Refusal(limit)
        );
        assert_eq!(
            MeasureFailure::from_codec(cadmpeg_core::CodecError::ResourceLimit(limit)),
            MeasureFailure::Refusal(limit)
        );
    }
}
