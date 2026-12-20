// SPDX-License-Identifier: Apache-2.0
//! Why a feature, or an operand of it, is not read.

/// A control that the history form of an operation cannot state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Control {
    PeerCombine,
    HollowShell,
    OutwardShell,
    LimitOffset,
    Draft,
    SecondDirection,
    SecondDirectionDraft,
    SweepBoolean,
    SweepProfile,
    SweepScale,
}

/// What a refusal is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cause {
    Control(Control),
    /// The list of a feature's parameters.
    Parameters,
    /// The stored parameter of that id.
    Parameter(String),
    /// The profile selection.
    Profile,
    BodyFaceProfile,
    /// The axis selection.
    Axis,
    /// The stored state before the feature.
    State,
    /// The profile and path of a sweep.
    SweepOperands,
    /// The bodies of a Boolean.
    BooleanBodies,
    /// The work budget of a sweep path.
    PathBudget,
    /// A control of a shell outside the stored and specified forms.
    ShellForm,
    /// The sense of a negative revolve angle.
    NegativeAngle,
    /// A stored form with no decoder.
    Form,
    Other,
}

/// A value that is not read.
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

    /// The refusal with `context` before its reason.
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

/// The result of reading a value.
pub(crate) type Reading<T> = Result<T, Refusal>;
