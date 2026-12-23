// SPDX-License-Identifier: Apache-2.0
//! Legacy cache slots, cache contracts, and fit tolerances.

use super::revision_forms::RevisionCacheForm;
use crate::scalar::NonNegativeReal;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What a write to a revision-gated cache form found.
pub(super) enum RevisionCacheWrite {
    /// The form states a solved cache, whose tolerance the write states.
    Written,
    /// The form states a parameterization, which has no solved cache.
    Parameterized,
    /// The construction owns no revision-gated cache form.
    NoForm,
    /// Scaling the held tolerance overflowed.
    InvalidValue(f64),
}

impl RevisionCacheWrite {
    /// The outcome the fit-tolerance setter states for this write.
    pub(super) const fn into_set_result(self) -> Result<(), CacheContractError> {
        match self {
            Self::Written => Ok(()),
            Self::Parameterized => Err(CacheContractError::Parameterized),
            Self::NoForm => Err(CacheContractError::Layout(NO_LEGACY_SLOT)),
            Self::InvalidValue(value) => Err(CacheContractError::InvalidValue { value }),
        }
    }
}

/// Whether a tolerance write states the value or only raises to it.
#[derive(Clone, Copy)]
pub(super) enum ToleranceWrite {
    /// State the value in place of the tolerance the form carries.
    State(FitTolerance),
    /// Keep the tolerance the form carries unless the value exceeds it.
    Raise(FitTolerance),
    /// Scale the tolerance already carried by a solved cache.
    Scale(crate::scalar::PositiveReal),
}

/// State the fit tolerance of an optional solved cache form.
pub(super) fn write_revision_form_tolerance<P>(
    form: Option<&mut RevisionCacheForm<P>>,
    write: ToleranceWrite,
) -> RevisionCacheWrite {
    form.map_or(RevisionCacheWrite::NoForm, |form| {
        form.write_fit_tolerance(write)
    })
}

/// State the fit tolerance of the revision form that a cache contract holds.
/// `cache` selects the form's cache.
pub(super) fn write_contract_tolerance<F, P>(
    contract: Option<&mut CacheContract<F>>,
    cache: impl FnOnce(&mut F) -> &mut RevisionCacheForm<P>,
    write: ToleranceWrite,
) -> RevisionCacheWrite {
    write_revision_form_tolerance(contract.and_then(CacheContract::form_mut).map(cache), write)
}

/// The outcome of clearing the fit tolerance of a revision-gated cache form: a
/// solved cache cannot lose the tolerance it states, and a parameterized form
/// states none to lose.
pub(super) const fn clear_revision_form_tolerance<P>(
    form: Option<&RevisionCacheForm<P>>,
) -> Result<(), CacheContractError> {
    match form {
        Some(RevisionCacheForm::SolvedCache { .. }) => Err(CacheContractError::MissingSolved),
        Some(RevisionCacheForm::Parameterization(_)) | None => Ok(()),
    }
}

/// A finite, non-negative fit tolerance.
#[derive(
    Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize, cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "f64", into = "f64")]
pub struct FitTolerance(f64);

one_zero_wrapper!(FitTolerance);

impl FitTolerance {
    /// A zero fit tolerance.
    pub const ZERO: Self = Self(0.0);

    /// Admit a finite, non-negative fit tolerance.
    pub fn try_new(value: f64) -> Result<Self, CacheContractError> {
        if value.is_finite() && value >= 0.0 {
            Ok(Self(value))
        } else {
            Err(CacheContractError::InvalidValue { value })
        }
    }

    /// The fit tolerance in carrier units.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }

    /// The tolerance times `scale`.
    ///
    /// A positive scale keeps the sign of a non-negative tolerance: zero
    /// stays zero, and rounding does not change a sign. The product is
    /// refused only when it overflows.
    #[must_use]
    pub fn scaled(self, scale: crate::scalar::PositiveReal) -> Option<Self> {
        let value = self.0 * scale.get();
        value.is_finite().then_some(Self(value))
    }
}

impl TryFrom<f64> for FitTolerance {
    type Error = CacheContractError;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl From<FitTolerance> for f64 {
    fn from(value: FitTolerance) -> Self {
        value.get()
    }
}

/// A fit tolerance admits exactly the finite, non-negative values.
impl From<NonNegativeReal> for FitTolerance {
    fn from(value: NonNegativeReal) -> Self {
        Self(value.get())
    }
}

/// Fit contract of a solved cache that the construction states itself, used by
/// constructions with no revision-gated [`RevisionCacheForm`].
///
/// A stated tolerance, when present, is less than the effective tolerance.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "LegacyCacheWire", into = "LegacyCacheWire")]
pub struct LegacyCache {
    fit_tolerance: FitTolerance,
    stated_fit_tolerance: Option<FitTolerance>,
}

/// Fit contract of a solved cache that the construction states itself, used by
/// constructions with no revision-gated [`RevisionCacheForm`].
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "LegacyCache"))]
#[serde(deny_unknown_fields)]
struct LegacyCacheWire {
    /// Effective fit tolerance of the solved cache.
    fit_tolerance: FitTolerance,
    /// Fit tolerance the source record states, present when a completed
    /// carrier raised the effective tolerance above it. It is less than
    /// `fit_tolerance`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_stated_fit_tolerance"
    )]
    stated_fit_tolerance: Option<FitTolerance>,
}

cadmpeg_core::named_optional_field!(
    deserialize_stated_fit_tolerance,
    FitTolerance,
    "stated_fit_tolerance"
);

impl From<LegacyCache> for LegacyCacheWire {
    fn from(value: LegacyCache) -> Self {
        Self {
            fit_tolerance: value.fit_tolerance,
            stated_fit_tolerance: value.stated_fit_tolerance,
        }
    }
}

impl TryFrom<LegacyCacheWire> for LegacyCache {
    type Error = CacheContractError;

    fn try_from(wire: LegacyCacheWire) -> Result<Self, Self::Error> {
        match wire.stated_fit_tolerance {
            Some(stated) => Self::with_stated(wire.fit_tolerance, stated),
            None => Ok(Self::new(wire.fit_tolerance)),
        }
    }
}

impl crate::one_zero::OneZero for LegacyCache {
    fn one_zero(&mut self) {
        crate::one_zero::OneZero::one_zero(&mut self.fit_tolerance);
        crate::one_zero::OneZero::one_zero(&mut self.stated_fit_tolerance);
    }
}

impl LegacyCache {
    /// A legacy cache with this fit tolerance.
    #[must_use]
    pub const fn new(fit_tolerance: FitTolerance) -> Self {
        Self {
            fit_tolerance,
            stated_fit_tolerance: None,
        }
    }

    /// A legacy cache whose effective tolerance a completed carrier raised
    /// above the tolerance the source record states.
    ///
    /// The stated tolerance must be less than the effective one.
    pub fn with_stated(
        fit_tolerance: FitTolerance,
        stated: FitTolerance,
    ) -> Result<Self, CacheContractError> {
        if stated.get() < fit_tolerance.get() {
            Ok(Self {
                fit_tolerance,
                stated_fit_tolerance: Some(stated),
            })
        } else {
            Err(CacheContractError::StatedAboveEffective {
                stated: stated.get(),
                effective: fit_tolerance.get(),
            })
        }
    }

    /// The effective fit tolerance of the solved cache.
    #[must_use]
    pub const fn fit_tolerance(&self) -> FitTolerance {
        self.fit_tolerance
    }

    /// The fit tolerance the source record states, present only when it is
    /// less than the effective tolerance.
    #[must_use]
    pub const fn stated_fit_tolerance(&self) -> Option<FitTolerance> {
        self.stated_fit_tolerance
    }

    /// The fit tolerance the source record states.
    #[must_use]
    pub const fn stated(&self) -> FitTolerance {
        match self.stated_fit_tolerance {
            Some(stated) => stated,
            None => self.fit_tolerance,
        }
    }

    /// Raise the effective tolerance to `value`, keeping the stated one.
    pub(super) fn raise(&mut self, value: FitTolerance) {
        if value.get() > self.fit_tolerance.get() {
            self.stated_fit_tolerance = Some(self.stated());
            self.fit_tolerance = value;
        }
    }

    /// Scale the effective and the stated tolerance. A stated tolerance that
    /// rounds to the scaled effective one is no longer stated separately.
    pub(super) fn scaled(
        self,
        scale: crate::scalar::PositiveReal,
    ) -> Result<Self, CacheContractError> {
        let scale_one = |value: FitTolerance| {
            value
                .scaled(scale)
                .ok_or_else(|| CacheContractError::InvalidValue {
                    value: value.get() * scale.get(),
                })
        };
        let fit_tolerance = scale_one(self.fit_tolerance)?;
        match self.stated_fit_tolerance.map(scale_one).transpose()? {
            Some(stated) if stated.get() < fit_tolerance.get() => {
                Self::with_stated(fit_tolerance, stated)
            }
            _ => Ok(Self::new(fit_tolerance)),
        }
    }

    /// A legacy cache stating an admissible fit tolerance.
    pub fn try_new(fit_tolerance: f64) -> Result<Self, CacheContractError> {
        FitTolerance::try_new(fit_tolerance).map(Self::new)
    }
}

/// The cache contract of a construction that has both a legacy and a
/// revision-gated layout: the tolerance is stated in exactly one of them.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CacheContract_{F}"))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CacheContract<F> {
    /// The construction states its own solved-cache tolerance.
    Legacy {
        /// Solved-cache fit contract.
        cache: LegacyCache,
    },
    /// Revision-gated layout, which states the tolerance in its cache form.
    Revision {
        /// Revision-gated form.
        form: F,
    },
}

impl<F> CacheContract<F> {
    /// The contract an optional revision-gated form states.
    #[must_use]
    pub fn from_form(form: Option<F>) -> Option<Self> {
        form.map(|form| Self::Revision { form })
    }

    /// The revision-gated form, absent in the legacy layout.
    #[must_use]
    pub const fn form(&self) -> Option<&F> {
        match self {
            Self::Revision { form } => Some(form),
            Self::Legacy { .. } => None,
        }
    }

    /// Mutable revision-gated form, absent in the legacy layout.
    pub const fn form_mut(&mut self) -> Option<&mut F> {
        match self {
            Self::Revision { form } => Some(form),
            Self::Legacy { .. } => None,
        }
    }

    /// The solved-cache fit contract of the legacy layout, absent in the
    /// revision layout.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        match self {
            Self::Legacy { cache } => Some(*cache),
            Self::Revision { .. } => None,
        }
    }

    /// Slot that states or clears a legacy contract, absent in the revision
    /// layout.
    pub(super) fn legacy_cache_home(
        contract: &mut Option<Self>,
    ) -> Option<&mut dyn LegacyCacheHome> {
        match contract {
            Some(Self::Revision { .. }) => None,
            Some(Self::Legacy { .. }) | None => Some(contract),
        }
    }
}

/// A member that holds a solved-cache fit contract or states none.
pub(super) trait LegacyCacheHome {
    /// The contract it holds.
    fn held_mut(&mut self) -> Option<&mut LegacyCache>;
    /// Replace the contract it holds.
    fn set(&mut self, cache: Option<LegacyCache>);
}

impl LegacyCacheHome for Option<LegacyCache> {
    fn held_mut(&mut self) -> Option<&mut LegacyCache> {
        self.as_mut()
    }

    fn set(&mut self, cache: Option<LegacyCache>) {
        *self = cache;
    }
}

impl<F> LegacyCacheHome for Option<CacheContract<F>> {
    fn held_mut(&mut self) -> Option<&mut LegacyCache> {
        match self {
            Some(CacheContract::Legacy { cache }) => Some(cache),
            Some(CacheContract::Revision { .. }) | None => None,
        }
    }

    fn set(&mut self, cache: Option<LegacyCache>) {
        *self = cache.map(|cache| CacheContract::Legacy { cache });
    }
}

/// A fit tolerance, or the cache contract that states it, is not admissible.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CacheContractError {
    /// A fit tolerance is negative or non-finite.
    #[error("fit_tolerance must be finite and non-negative, got {value}")]
    InvalidValue {
        /// Rejected tolerance.
        value: f64,
    },
    /// A parameterized cache form states no solved-cache tolerance.
    #[error("a parameterized cache form states no fit tolerance")]
    Parameterized,
    /// A solved cache form cannot lose its required tolerance.
    #[error("a solved cache form states a fit tolerance")]
    MissingSolved,
    /// The construction's layout states no solved-cache tolerance.
    #[error("{0}")]
    Layout(&'static str),
    /// A legacy cache states a source tolerance that is not less than its
    /// effective tolerance.
    #[error("stated_fit_tolerance {stated} must be less than fit_tolerance {effective}")]
    StatedAboveEffective {
        /// Rejected stated tolerance.
        stated: f64,
        /// Effective tolerance of the cache.
        effective: f64,
    },
}

impl From<CacheContractError> for cadmpeg_core::CodecError {
    fn from(error: CacheContractError) -> Self {
        Self::Malformed(error.to_string())
    }
}

/// A rejected procedural definition or cache contract.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ProceduralGeometryError {
    /// A local construction field violates its numeric contract.
    #[error("{0}")]
    Payload(&'static str),
    /// The cache contract is invalid for the definition.
    #[error(transparent)]
    Cache(#[from] CacheContractError),
    /// A member list violates its member contract.
    #[error(transparent)]
    Members(#[from] crate::members::BodySelectionError),
}

/// A construction whose layout states no solved-cache fit tolerance.
pub(super) const NO_LEGACY_SLOT: &str = "this construction states no solved-cache fit tolerance";

pub(super) const PARAMETERIZED_NO_SOLVED_CACHE: &str =
    "a parameterized cache form takes no solved-cache fit tolerance";

/// A construction whose layout always states one.
pub(super) const REQUIRED_LEGACY_SLOT: &str =
    "this construction states a solved-cache fit tolerance";

/// The legacy solved-cache slot of one surface construction, borrowed for
/// writing.
///
/// A layout that may omit the cache lends `Optional`; a layout that always
/// states one lends `Required`, which is why losing the cache is the one
/// refusal a slot makes. Surface-only: `ProceduralCurveDefinition` has no
/// `Required` slot, so a curve lends its [`LegacyCacheHome`].
pub(super) enum LegacyCacheSlot<'a> {
    /// Slot of a layout whose record may state no cache.
    Optional(&'a mut dyn LegacyCacheHome),
    /// Slot of a layout that always states a cache.
    Required(&'a mut LegacyCache),
}

impl LegacyCacheSlot<'_> {
    /// Replace the cache the slot holds.
    pub(super) fn set(&mut self, cache: Option<LegacyCache>) -> Result<(), CacheContractError> {
        match (self, cache) {
            (Self::Optional(slot), cache) => {
                slot.set(cache);
                Ok(())
            }
            (Self::Required(slot), Some(cache)) => {
                **slot = cache;
                Ok(())
            }
            (Self::Required(_), None) => Err(CacheContractError::Layout(REQUIRED_LEGACY_SLOT)),
        }
    }

    /// Scale the tolerance held by this slot, if the optional cache is present.
    pub(super) fn scale_fit_tolerance(
        &mut self,
        scale: crate::scalar::PositiveReal,
    ) -> Result<(), CacheContractError> {
        let cache = match self {
            Self::Optional(slot) => slot.held_mut(),
            Self::Required(cache) => Some(&mut **cache),
        };
        if let Some(cache) = cache {
            *cache = cache.scaled(scale)?;
        }
        Ok(())
    }
}
