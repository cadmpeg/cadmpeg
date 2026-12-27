// SPDX-License-Identifier: Apache-2.0
//! Procedural surface carriers, spline parameters, and surface definitions.

use super::blends::RollingBallJetStations;
use super::helix::HelixSurfaceConstruction;
use super::legacy_cache::{
    write_revision_form_tolerance, CacheContractError, FitTolerance, LegacyCache, LegacyCacheSlot,
    RevisionCacheWrite, ToleranceWrite, NO_LEGACY_SLOT,
};
use super::revision_forms::{
    RevisionCacheForm, RevisionCompoundLoftConstruction, RevisionG2BlendConstruction,
    RevisionSurfaceForm, RevisionSurfaceParameterization, VariableBlendCache,
};
use super::skin_surfaces::RevisionSkinConstruction;
use super::tsplines::TSplineSurfaceConstruction;
use super::OffsetAsm;
use crate::ids::{CurveId, PcurveId, SurfaceId, UnknownId};
use crate::math::Vector3;
use crate::scalar::FiniteReal;
use crate::transform::Transform;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Mutually exclusive legacy and revision-gated exact-spline layouts.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(bound = "R: JsonSchema + Serialize"))]
#[derive(cadmpeg_derive::Identities)]
pub enum ExactSpline<R = f64> {
    /// Pre-revision record. Its U and V ranges are the construction's
    /// `parameter_ranges`.
    Legacy {
        /// ASM integer after the parameter ranges.
        extension: i64,
        /// Solved-cache fit contract this layout states itself.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_cache"
        )]
        cache: Option<LegacyCache>,
    },
    /// Revision-gated layout with optional interval bounds and shared form.
    Revision {
        /// Unextended U and V parameter intervals with optional bounds. A
        /// reversed pair states no interval.
        intervals: [[Option<R>; 2]; 2],
        /// Native ASM extension enum following the intervals.
        extension: i64,
        /// Required revision-gated form.
        form: Box<RevisionSurfaceForm<Vec<bool>, R>>,
    },
}

/// Neutral semantics for a procedural surface.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum ProceduralSurfaceDefinition {
    /// Exact native NURBS surface with retained parameter fields.
    Exact(super::surface_payloads::ExactSurfacePayload),
    /// Ordered native compound of a solved surface and component surfaces.
    Compound(super::surface_payloads::CompoundSurfacePayload),
    /// Exact rectangular restriction of an embedded support surface.
    SubSurface(super::surface_payloads::SubSurfaceConstruction),
    /// Taper of a support surface around a reference curve.
    Taper(super::surface_payloads::TaperSurfaceConstruction),
    /// Native loft defined by two section graphs and an ASM loft record.
    Loft(super::surface_payloads::LoftSurfacePayload),
    /// Native compound-loft construction.
    CompoundLoft(super::surface_payloads::CompoundLoftSurfacePayload),
    /// Revision-gated compound-loft construction.
    RevisionCompoundLoft {
        /// Complete native revision-gated compound-loft graph.
        construction: Box<RevisionCompoundLoftConstruction>,
    },
    /// Native scaled compound-loft construction.
    ScaledCompoundLoft(super::surface_payloads::ScaledCompoundLoftSurfacePayload),
    /// Native skinned spline surface.
    Skin(super::surface_payloads::SkinSurfacePayload),
    /// Revision-integer skinned spline surface.
    RevisionSkin {
        /// Complete native revision-integer skin graph.
        construction: Box<RevisionSkinConstruction>,
    },
    /// Native surface defined by recursive law formulas.
    Law(super::surface_payloads::LawSurfacePayload),
    /// Native curve-network spline surface.
    Net(super::surface_payloads::NetSurfacePayload),
    /// Native curvature-continuous two-sided blend.
    G2Blend(super::surface_payloads::G2BlendSurfacePayload),
    /// Revision-gated curvature-continuous blend in the variable-blend side
    /// layout.
    RevisionG2Blend {
        /// Complete native revision-gated G2 construction graph.
        construction: Box<RevisionG2BlendConstruction>,
    },
    /// Native variable-radius two-sided blend.
    VariableBlend(super::surface_payloads::VariableBlendSurfacePayload),
    /// Native vertex-blend patch.
    VertexBlend(super::surface_payloads::VertexBlendSurfacePayload),
    /// Translation of a directrix along a direction.
    Extrusion(super::surface_payloads::ExtrusionSurfaceConstruction),
    /// Unbounded linear sweep of a directrix.
    LinearSweep(super::surface_payloads::LinearSweepSurfaceConstruction),
    /// Revolution of a directrix about an axis.
    Revolution(super::surface_payloads::RevolutionSurfaceConstruction),
    /// Full revolution of a directrix about an axis.
    AxisRevolution(super::surface_payloads::AxisRevolutionSurfaceConstruction),
    /// Sum of two ordered curves from a base point.
    Sum(super::surface_payloads::SumSurfaceConstruction),
    /// Sweep of a profile along a spine.
    Sweep(super::surface_payloads::SweepSurfacePayload),
    /// T-spline face with its shared subtransform program.
    TSpline {
        /// Complete native T-spline wrapper construction.
        construction: Box<TSplineSurfaceConstruction>,
    },
    /// Surface generated along an inline circular or linear helix path.
    Helix {
        /// Complete native helix-surface construction.
        construction: Box<HelixSurfaceConstruction>,
    },
    /// Native deformable spline surface.
    Deformable(super::surface_payloads::DeformableSurfacePayload),
    /// Offset from a support surface.
    Offset(super::surface_payloads::OffsetSurfaceConstruction),
    /// Rectangular parameter sub-range of a support surface.
    Subset(super::surface_payloads::SubsetSurfaceConstruction),
    /// Affine replica of a surface carrier, retaining the parent surface
    /// construction and its parameter domain.
    Replica {
        /// Surface being replicated.
        source: SurfaceId,
        /// Affine map from the parent surface coordinates to this surface.
        transform: Transform,
    },
    /// Parallel offset from a support surface.
    ParallelOffset(super::surface_payloads::ParallelOffsetSurfaceConstruction),
    /// Self-intersecting torus with an explicitly selected outer or inner sheet.
    DegenerateTorus {
        /// Whether the outer sheet is selected at the self-intersection.
        select_outer: bool,
    },
    /// Surface domain bounded by ordered curves on a supporting surface.
    CurveBounded {
        /// Supporting surface whose parameterization defines the domain.
        support: SurfaceId,
        /// Boundary curves on the support.
        boundaries: Vec<CurveId>,
        /// Parameter-space carriers used by surface-curve boundary segments.
        ///
        /// These are separate from `boundaries`: one STEP surface curve can
        /// carry both a model-space curve and pcurves on the support surface.
        boundary_pcurves: Vec<PcurveId>,
        /// Whether the support's natural outer boundary is implicit.
        implicit_outer: bool,
    },
    /// Ruled surface joining two directrices.
    Ruled {
        /// First bounding curve of the ruled surface.
        first: CurveId,
        /// Second bounding curve of the ruled surface.
        second: CurveId,
        /// Solved-cache fit contract this construction states itself.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_cache"
        )]
        cache: Option<LegacyCache>,
    },
    /// Rolling-ball or law-driven blend between two support surfaces.
    Blend(super::surface_payloads::BlendSurfacePayload),
    /// Rolling-ball surface defined by aligned quintic value/derivative jets.
    RollingBallJet(RollingBallJetStations),
    /// Preserved construction without a neutral interpretation.
    Unknown {
        /// Reference to the preserved raw source record, when retained.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_record"
        )]
        record: Option<UnknownId>,
        /// Solved-cache fit contract this construction states itself.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_cache"
        )]
        cache: Option<LegacyCache>,
    },
}

macro_rules! dispatch_revision_cache {
    ($self:expr, $cache_fn:ident, $form_fn:ident, $as_ref:ident $(, $m:ident)?) => {
        match $self {
            Self::Exact(payload) => payload.$cache_fn(),
            Self::Taper(payload) => payload.$cache_fn(),
            Self::Extrusion(payload) => payload.$cache_fn(),
            Self::Revolution(payload) => payload.$cache_fn(),
            Self::Sum(payload) => payload.$cache_fn(),
            Self::Offset(payload) => payload.$cache_fn(),
            Self::Loft(payload) => payload.$cache_fn(),
            Self::RevisionCompoundLoft { construction } => Some(&$($m)? construction.cache),
            Self::RevisionSkin { construction } => Some(&$($m)? construction.cache),
            Self::RevisionG2Blend { construction } => Some(&$($m)? construction.cache),
            Self::Sweep(payload) => payload.$cache_fn(),
            Self::TSpline { construction } => construction
                .cache
                .$as_ref()
                .and_then(super::legacy_cache::CacheContract::$form_fn)
                .map(|form| &$($m)? form.cache),
            Self::Deformable(payload) => payload.$cache_fn(),
            Self::Blend(payload) => payload.$cache_fn(),
            _ => None,
        }
    };
}

impl ProceduralSurfaceDefinition {
    pub(super) fn revision_cache(
        &self,
    ) -> Option<&RevisionCacheForm<RevisionSurfaceParameterization<FiniteReal>>> {
        dispatch_revision_cache!(self, revision_cache, form, as_ref)
    }

    pub(super) fn revision_cache_mut(
        &mut self,
    ) -> Option<&mut RevisionCacheForm<RevisionSurfaceParameterization<FiniteReal>>> {
        dispatch_revision_cache!(self, revision_cache_mut, form_mut, as_mut, mut)
    }

    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: ToleranceWrite,
    ) -> RevisionCacheWrite {
        write_revision_form_tolerance(self.revision_cache_mut(), write)
    }

    /// The support and signed distance of a uniform offset. The offset runs
    /// along the oriented unit normal of the support.
    #[must_use]
    pub fn uniform_offset(&self) -> Option<(&SurfaceId, FiniteReal)> {
        match self {
            Self::Offset(payload) => Some((payload.support(), payload.distance())),
            Self::ParallelOffset(payload) => Some((payload.support(), payload.distance())),
            _ => None,
        }
    }

    /// Whether the construction owns a revision-gated cache form, which then
    /// states its solved-cache fit tolerance.
    #[must_use]
    pub fn owns_revision_cache(&self) -> bool {
        self.revision_cache().is_some() || matches!(self, Self::VariableBlend(..))
    }
}

impl ProceduralSurfaceDefinition {
    /// Solved-cache fit contract this construction states outside a
    /// revision-gated cache form.
    #[must_use]
    pub fn legacy_cache(&self) -> Option<LegacyCache> {
        match self {
            Self::Exact(payload) => payload.legacy_cache(),
            Self::Compound(payload) => payload.legacy_cache(),
            Self::Taper(payload) => payload.legacy_cache(),
            Self::Loft(payload) => payload.legacy_cache(),
            Self::CompoundLoft(payload) => payload.legacy_cache(),
            Self::ScaledCompoundLoft(payload) => payload.legacy_cache(),
            Self::Skin(payload) => payload.legacy_cache(),
            Self::Law(payload) => payload.legacy_cache(),
            Self::Net(payload) => payload.legacy_cache(),
            Self::G2Blend(payload) => payload.legacy_cache(),
            Self::Extrusion(payload) => payload.legacy_cache(),
            Self::Revolution(payload) => payload.legacy_cache(),
            Self::Sum(payload) => payload.legacy_cache(),
            Self::Sweep(payload) => payload.legacy_cache(),
            Self::TSpline { construction } => construction.legacy_cache(),
            Self::Deformable(payload) => payload.legacy_cache(),
            Self::Offset(payload) => payload.legacy_cache(),
            Self::Subset(payload) => payload.legacy_cache(),
            Self::Blend(payload) => payload.legacy_cache(),
            Self::Ruled { cache, .. } | Self::Unknown { cache, .. } => *cache,
            Self::SubSurface(_)
            | Self::RevisionCompoundLoft { .. }
            | Self::RevisionSkin { .. }
            | Self::RevisionG2Blend { .. }
            | Self::VariableBlend(_)
            | Self::VertexBlend(_)
            | Self::LinearSweep(_)
            | Self::AxisRevolution(_)
            | Self::Helix { .. }
            | Self::Replica { .. }
            | Self::ParallelOffset(_)
            | Self::DegenerateTorus { .. }
            | Self::CurveBounded { .. }
            | Self::RollingBallJet(_) => None,
        }
    }

    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        match self {
            Self::Exact(payload) => payload.legacy_cache_slot_mut(),
            Self::Compound(payload) => {
                Some(LegacyCacheSlot::Optional(payload.legacy_cache_slot_mut()))
            }
            Self::Taper(payload) => payload
                .legacy_cache_slot_mut()
                .map(LegacyCacheSlot::Optional),
            Self::Loft(payload) => payload.legacy_cache_slot_mut(),
            Self::CompoundLoft(payload) => {
                Some(LegacyCacheSlot::Optional(payload.legacy_cache_slot_mut()))
            }
            Self::ScaledCompoundLoft(payload) => {
                Some(LegacyCacheSlot::Optional(payload.legacy_cache_slot_mut()))
            }
            Self::Skin(payload) => Some(LegacyCacheSlot::Optional(payload.legacy_cache_slot_mut())),
            Self::Law(payload) => payload.legacy_cache_slot_mut(),
            Self::Net(payload) => Some(LegacyCacheSlot::Optional(payload.legacy_cache_slot_mut())),
            Self::G2Blend(payload) => {
                Some(LegacyCacheSlot::Optional(payload.legacy_cache_slot_mut()))
            }
            Self::Extrusion(payload) => payload
                .legacy_cache_slot_mut()
                .map(LegacyCacheSlot::Optional),
            Self::Revolution(payload) => payload
                .legacy_cache_slot_mut()
                .map(LegacyCacheSlot::Optional),
            Self::Sum(payload) => payload
                .legacy_cache_slot_mut()
                .map(LegacyCacheSlot::Optional),
            Self::Sweep(payload) => payload.legacy_cache_slot_mut(),
            Self::TSpline { construction } => construction
                .legacy_cache_slot_mut()
                .map(LegacyCacheSlot::Optional),
            Self::Deformable(payload) => payload.legacy_cache_slot_mut(),
            Self::Offset(payload) => payload.legacy_cache_slot_mut(),
            Self::Subset(payload) => {
                Some(LegacyCacheSlot::Optional(payload.legacy_cache_slot_mut()))
            }
            Self::Blend(payload) => payload
                .legacy_cache_slot_mut()
                .map(LegacyCacheSlot::Optional),
            Self::Ruled { cache, .. } | Self::Unknown { cache, .. } => {
                Some(LegacyCacheSlot::Optional(cache))
            }
            Self::SubSurface(_)
            | Self::RevisionCompoundLoft { .. }
            | Self::RevisionSkin { .. }
            | Self::RevisionG2Blend { .. }
            | Self::VariableBlend(_)
            | Self::VertexBlend(_)
            | Self::LinearSweep(_)
            | Self::AxisRevolution(_)
            | Self::Helix { .. }
            | Self::Replica { .. }
            | Self::ParallelOffset(_)
            | Self::DegenerateTorus { .. }
            | Self::CurveBounded { .. }
            | Self::RollingBallJet(_) => None,
        }
    }

    /// State or clear the legacy solved-cache fit contract.
    ///
    /// Fallible in both directions, because a surface construction can hold a
    /// cache it cannot lose. A layout that states none refuses `Some`, and a
    /// `LawSurfaceTail::Full` tail, whose `Required` slot always states a
    /// tolerance, refuses `None`.
    pub fn set_legacy_cache(
        &mut self,
        cache: Option<LegacyCache>,
    ) -> Result<(), CacheContractError> {
        match self.legacy_cache_slot_mut() {
            Some(mut slot) => slot.set(cache),
            None => cache.map_or(Ok(()), |_| Err(CacheContractError::Layout(NO_LEGACY_SLOT))),
        }
    }

    /// Effective fit tolerance of the solved cache: a revision-gated form
    /// states it in its cache form, a legacy layout in the cache it holds.
    #[must_use]
    pub fn cache_fit_tolerance(&self) -> Option<FitTolerance> {
        if let Self::VariableBlend(payload) = self {
            return payload.construction().cache.fit_tolerance();
        }
        self.revision_cache().map_or_else(
            || self.legacy_cache().map(|cache| cache.fit_tolerance()),
            RevisionCacheForm::fit_tolerance,
        )
    }

    /// Change the effective fit tolerance without permitting a parameterized
    /// cache to acquire one or a solved cache to lose it.
    pub fn set_cache_fit_tolerance(
        &mut self,
        value: Option<FitTolerance>,
    ) -> Result<(), CacheContractError> {
        if let Self::VariableBlend(payload) = self {
            return payload.write_cache_fit_tolerance(value);
        }
        self.write_revision_fit_tolerance(ToleranceWrite::State(value))
            .or_legacy(value.is_some(), || {
                self.set_legacy_cache(value.map(LegacyCache::new))
            })
    }

    pub(super) fn scale_cache_fit_tolerance(
        &mut self,
        scale: crate::scalar::PositiveReal,
    ) -> Result<(), CacheContractError> {
        if let Self::VariableBlend(payload) = self {
            return payload.scale_cache_fit_tolerance(scale);
        }
        self.write_revision_fit_tolerance(ToleranceWrite::Scale(scale))
            .or_legacy(false, || {
                self.legacy_cache_slot_mut()
                    .map_or(Ok(()), |mut slot| slot.scale_fit_tolerance(scale))
            })
    }
}

pub(super) fn set_variable_blend_cache(
    cache: &mut VariableBlendCache<FiniteReal>,
    value: Option<FitTolerance>,
) -> Result<(), CacheContractError> {
    match (cache, value) {
        (VariableBlendCache::Parameterization { .. }, Some(_)) => {
            Err(CacheContractError::Parameterized)
        }
        (VariableBlendCache::Parameterization { .. } | VariableBlendCache::Stale {}, None) => {
            Ok(())
        }
        (VariableBlendCache::Current { fit_tolerance, .. }, Some(value)) => {
            *fit_tolerance = value;
            Ok(())
        }
        (VariableBlendCache::Current { .. }, None) => Err(CacheContractError::MissingSolved),
        (VariableBlendCache::Stale {}, Some(_)) => Err(CacheContractError::Layout(
            "a stale variable-blend cache states no fit tolerance",
        )),
    }
}

/// Subtype-specific tail of a native taper spline surface.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum TaperSurfaceKind<R = f64, V = Vector3> {
    /// Standard taper without a subtype-specific tail.
    Standard {},
    /// Orthogonal taper with a native sense flag.
    Orthogonal {
        /// Native orientation sense.
        sense: bool,
    },
    /// Edge taper with a model-space draft vector.
    Edge {
        /// Native draft vector.
        draft: V,
    },
    /// Shadow taper with a pre-factored draft angle.
    Shadow {
        /// Native draft vector.
        draft: V,
        /// Stored draft-angle sine.
        sine: R,
        /// Stored draft-angle cosine.
        cosine: R,
    },
    /// Ruled taper with a pre-factored angle and factor.
    Ruled {
        /// Native draft vector.
        draft: V,
        /// Stored draft-angle sine.
        sine: R,
        /// Stored draft-angle cosine.
        cosine: R,
        /// Native ruled-taper factor.
        factor: R,
    },
    /// Swept taper with a pre-factored draft angle.
    Swept {
        /// Native draft vector.
        draft: V,
        /// Stored draft-angle sine.
        sine: R,
        /// Stored draft-angle cosine.
        cosine: R,
    },
}

cadmpeg_core::named_optional_field!(deserialize_cache, LegacyCache, "cache");
cadmpeg_core::named_optional_field!(deserialize_record, UnknownId, "record");
