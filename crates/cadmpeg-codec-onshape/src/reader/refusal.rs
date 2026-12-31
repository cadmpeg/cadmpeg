// SPDX-License-Identifier: Apache-2.0
//! Why a feature, or an operand of it, is not read.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Control {
    PeerCombine,
    LimitOffset,
    Draft,
    SecondDirection,
    SecondDirectionDraft,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cause {
    Control(Control),
    Parameters,
    Parameter(String),
    /// A row that the operation needs is not stored, so its default is unknown.
    Absent,
    Profile,
    BodyFaceProfile,
    Axis,
    State,
    BooleanBodies,
    PathBudget,
    NegativeAngle,
    /// A row of a hole of a later version, which the V2 definition does not
    /// state.
    HoleVersion,
    /// A pattern that is centered on its seed.
    CenteredPattern,
    Form,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) reason: String,
    pub(crate) cause: Cause,
}

impl Refusal {
    pub(super) fn new(cause: Cause, reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            cause,
        }
    }

    pub(super) fn control(control: Control, reason: impl Into<String>) -> Self {
        Self::new(Cause::Control(control), reason)
    }

    pub(super) fn form(reason: impl Into<String>) -> Self {
        Self::new(Cause::Form, reason)
    }

    pub(super) fn within(mut self, context: &str) -> Self {
        self.reason = format!("{context}: {}", self.reason);
        self
    }
}

impl From<String> for Refusal {
    fn from(reason: String) -> Self {
        Self::new(Cause::Other, reason)
    }
}

impl From<&str> for Refusal {
    fn from(reason: &str) -> Self {
        Self::new(Cause::Other, reason)
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.reason
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

pub(crate) type Reading<T> = Result<T, Refusal>;
