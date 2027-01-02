// SPDX-License-Identifier: Apache-2.0
//! Legacy cache slots, cache contracts, and fit tolerances.

use super::revision_forms::RevisionCacheForm;
use crate::scalar::NonNegativeReal;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(super) enum RevisionCacheWrite {
    Written,
    Parameterized,
    NoForm,
    /// A solved cache was asked to state no tolerance.
    MissingSolved,
    /// Scaling the held tolerance overflowed.
    InvalidValue(f64),
}

impl RevisionCacheWrite {
    /// The result of the write, which `legacy` finishes where the construction
    /// has no revision form. `needs_solved` refuses a parameterized form.
    pub(super) fn or_legacy(
        self,
        needs_solved: bool,
        legacy: impl FnOnce() -> Result<(), CacheContractError>,
    ) -> Result<(), CacheContractError> {
        match self {
            Self::Parameterized if needs_solved => Err(CacheContractError::Parameterized),
            Self::Written | Self::Parameterized => Ok(()),
            Self::NoForm => legacy(),
            Self::MissingSolved => Err(CacheContractError::MissingSolved),
            Self::InvalidValue(value) => Err(CacheContractError::InvalidValue { value }),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ToleranceWrite {
    State(Option<FitTolerance>),
    Raise(FitTolerance),
    Scale(crate::scalar::PositiveReal),
}

pub(super) fn write_revision_form_tolerance<P>(
    form: Option<&mut RevisionCacheForm<P>>,
    write: ToleranceWrite,
) -> RevisionCacheWrite {
    form.map_or(RevisionCacheWrite::NoForm, |form| {
        form.write_fit_tolerance(write)
    })
}

pub(super) fn write_contract_tolerance<F, P>(
    contract: Option<&mut CacheContract<F>>,
    cache: impl FnOnce(&mut F) -> &mut RevisionCacheForm<P>,
    write: ToleranceWrite,
) -> RevisionCacheWrite {
    write_revision_form_tolerance(contract.and_then(CacheContract::form_mut).map(cache), write)
}

pub(super) fn resolve_fit_tolerance<P>(
    revision: Option<&RevisionCacheForm<P>>,
    legacy: Option<LegacyCache>,
    from_legacy: fn(LegacyCache) -> FitTolerance,
) -> Option<FitTolerance> {
    revision.map_or_else(|| legacy.map(from_legacy), RevisionCacheForm::fit_tolerance)
}

pub(super) enum AsmCacheSlot<'a> {
    Legacy(&'a mut Option<LegacyCache>),
    Revision,
    Absent,
}

pub(super) fn asm_legacy_cache_slot<'a>(
    asm_slot: AsmCacheSlot<'a>,
    fallback: &'a mut Option<LegacyCache>,
) -> Option<LegacyCacheSlot<'a>> {
    match asm_slot {
        AsmCacheSlot::Legacy(slot) => Some(LegacyCacheSlot::Optional(slot)),
        AsmCacheSlot::Revision => None,
        AsmCacheSlot::Absent => Some(LegacyCacheSlot::Optional(fallback)),
    }
}

/// Emit `legacy_cache(&self)` and `legacy_cache_slot_mut(&mut self)` from one
/// listing of an enum's variant groups.
macro_rules! dispatch_legacy_cache {
    (
        home;
        direct: [$($direct:ident),* $(,)?];
        optional: [$($opt:ident),* $(,)?];
        inline: [$($inline:ident),* $(,)?];
        write_none: [$($wf_pat:pat),* $(,)?];
        read_only: [$($ro_variant:ident { $ro_field:ident, .. } => $ro_expr:expr),* $(,)?];
        none: [$($none:pat),* $(,)?];
    ) => {
        /// Solved-cache fit contract this construction states outside a
        /// revision-gated cache form.
        #[must_use]
        pub fn legacy_cache(&self) -> Option<LegacyCache> {
            match self {
                $(Self::$direct(payload) => payload.legacy_cache(),)*
                $(Self::$opt(payload) => payload.legacy_cache(),)*
                $(Self::$inline { cache, .. } => *cache,)*
                $(Self::$ro_variant { $ro_field, .. } => $ro_expr,)*
                $($none => None,)*
            }
        }

        pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<&mut dyn LegacyCacheHome> {
            match self {
                $(Self::$direct(payload) => Some(payload.legacy_cache_slot_mut()),)*
                $(Self::$opt(payload) => payload.legacy_cache_slot_mut(),)*
                $($wf_pat => None,)*
                $(Self::$inline { cache, .. } => Some(cache),)*
                $(Self::$ro_variant { .. } => None,)*
                $($none => None,)*
            }
        }
    };
    (
        slot;
        direct: [$($direct:ident),* $(,)?];
        optional: [$($opt:ident),* $(,)?];
        optional_named: [$($opt_name:ident { $opt_field:ident }),* $(,)?];
        pass: [$($pass:ident),* $(,)?];
        inline: [$($inline:ident),* $(,)?];
        none: [$($none:pat),* $(,)?];
    ) => {
        /// Solved-cache fit contract this construction states outside a
        /// revision-gated cache form.
        #[must_use]
        pub fn legacy_cache(&self) -> Option<LegacyCache> {
            match self {
                $(Self::$direct(payload) => payload.legacy_cache(),)*
                $(Self::$opt(payload) => payload.legacy_cache(),)*
                $(Self::$opt_name { $opt_field } => $opt_field.legacy_cache(),)*
                $(Self::$pass(payload) => payload.legacy_cache(),)*
                $(Self::$inline { cache, .. } => *cache,)*
                $($none => None,)*
            }
        }

        pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
            match self {
                $(Self::$direct(payload) => Some(LegacyCacheSlot::Optional(payload.legacy_cache_slot_mut())),)*
                $(Self::$opt(payload) => payload.legacy_cache_slot_mut().map(LegacyCacheSlot::Optional),)*
                $(Self::$opt_name { $opt_field } => $opt_field.legacy_cache_slot_mut().map(LegacyCacheSlot::Optional),)*
                $(Self::$pass(payload) => payload.legacy_cache_slot_mut(),)*
                $(Self::$inline { cache, .. } => Some(LegacyCacheSlot::Optional(cache)),)*
                $($none => None,)*
            }
        }
    };
}
pub(super) use dispatch_legacy_cache;

/// A finite, non-negative fit tolerance.
#[derive(
    Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize, cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "f64", into = "f64")]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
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

/// The cache fit tolerance of each procedural record that states one.
pub fn cache_fit_tolerances<'a, K, V, M>(
    records: impl IntoIterator<Item = (&'a K, Option<FitTolerance>)>,
) -> M
where
    K: ?Sized + 'a,
    V: From<FitTolerance>,
    M: FromIterator<(&'a K, V)>,
{
    records
        .into_iter()
        .filter_map(|(id, tolerance)| Some((id, V::from(tolerance?))))
        .collect()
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
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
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

    pub(super) fn raise(&mut self, value: FitTolerance) {
        if value.get() > self.fit_tolerance.get() {
            self.stated_fit_tolerance = Some(self.stated());
            self.fit_tolerance = value;
        }
    }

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
#[derive(cadmpeg_derive::Identities)]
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

    pub(super) fn legacy_cache_home(
        contract: &mut Option<Self>,
    ) -> Option<&mut dyn LegacyCacheHome> {
        match contract {
            Some(Self::Revision { .. }) => None,
            Some(Self::Legacy { .. }) | None => Some(contract),
        }
    }
}

/// The accessors of a construction whose field `cache` is an `Option` of a
/// legacy cache, or of a contract that states it in the legacy layout only.
macro_rules! owns_legacy_cache {
    (optional: $($owner:ident),+) => {
        $(
            impl $owner {
                /// Solved-cache fit contract this construction states.
                #[must_use]
                pub const fn legacy_cache(
                    &self,
                ) -> Option<$crate::geometry::legacy_cache::LegacyCache> {
                    self.cache
                }

                pub(super) const fn legacy_cache_slot_mut(
                    &mut self,
                ) -> &mut Option<$crate::geometry::legacy_cache::LegacyCache> {
                    &mut self.cache
                }
            }
        )+
    };
    (contract: $($owner:ident),+) => {
        $(
            impl $owner {
                /// Solved-cache fit contract this construction states, absent
                /// when a revision-gated form states it instead.
                #[must_use]
                pub fn legacy_cache(
                    &self,
                ) -> Option<$crate::geometry::legacy_cache::LegacyCache> {
                    self.cache
                        .as_ref()
                        .and_then($crate::geometry::legacy_cache::CacheContract::legacy_cache)
                }

                pub(super) fn legacy_cache_slot_mut(
                    &mut self,
                ) -> Option<&mut dyn $crate::geometry::legacy_cache::LegacyCacheHome> {
                    $crate::geometry::legacy_cache::CacheContract::legacy_cache_home(
                        &mut self.cache,
                    )
                }
            }
        )+
    };
}
pub(super) use owns_legacy_cache;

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

pub(super) const NO_LEGACY_SLOT: &str = "this construction states no solved-cache fit tolerance";

pub(super) const PARAMETERIZED_NO_SOLVED_CACHE: &str =
    "a parameterized cache form takes no solved-cache fit tolerance";

pub(super) const REQUIRED_LEGACY_SLOT: &str =
    "this construction states a solved-cache fit tolerance";

pub(super) enum LegacyCacheSlot<'a> {
    Optional(&'a mut dyn LegacyCacheHome),
    Required(&'a mut LegacyCache),
}

impl LegacyCacheSlot<'_> {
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
