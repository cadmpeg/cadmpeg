// SPDX-License-Identifier: Apache-2.0
//! Checked procedural surface payloads.

use super::blends::{
    BlendCrossSection, BlendRadiusLaw, BlendSupport, G2BlendConstruction, RollingBallConstruction,
    VertexBlendBoundaryGeometry, VertexBlendConstruction,
};
use super::deformable_surfaces::DeformableSurfaceConstruction;
use super::laws::LawSurfaceConstruction;
use super::legacy_cache::ProceduralGeometryError;
use super::legacy_cache::{CacheContract, LegacyCache, LegacyCacheSlot};
use super::lofts::{
    CompoundLoftConstruction, CompoundLoftTail, LoftBridgeToken, LoftRevisionForm, LoftSection,
    ScaledCompoundLoftConstruction, ScaledCompoundLoftShape,
};
use super::procedural_curves::CompoundComponent;
use super::procedural_curves::DirectedParameterRange;
use super::procedural_surfaces::ExactSpline;
use super::procedural_surfaces::TaperSurfaceKind;
use super::revision_forms::RevisionSurfaceForm;
use super::skin_surfaces::{NetSurfaceConstruction, SkinSurfaceConstruction};
use super::sweep_surfaces::SweepSurfaceConstruction;
use super::variable_blends::VariableBlendConstruction;
use super::OffsetAsm;
use crate::geometry::pcurve::PcurveGeometry;
use crate::ids::{CurveId, SurfaceId};
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::topology::IncreasingParameterInterval;
use crate::units::{DirectionAboveEpsilon, FiniteVector, UnitVector3};
use crate::units::{FinitePoint3, FiniteVector3};
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Admitted support surface restriction parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "SubSurfaceConstructionWire"))]
#[serde(try_from = "SubSurfaceConstructionWire")]
pub struct SubSurfaceConstruction {
    /// Embedded support surface whose parameterization is retained.
    support: SurfaceId,
    /// Finite U and V parameter intervals, each with its endpoints in stored order.
    parameter_ranges: [FiniteVector<2>; 2],
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct SubSurfaceConstructionWire {
    /// Embedded support surface whose parameterization is retained.
    support: SurfaceId,
    /// Finite U and V parameter intervals, each with its endpoints in stored order.
    parameter_ranges: [[f64; 2]; 2],
}

impl SubSurfaceConstruction {
    /// Admit the construction parameters.
    pub fn try_new(
        support: SurfaceId,
        parameter_ranges: [[f64; 2]; 2],
    ) -> Result<Self, ProceduralGeometryError> {
        Ok(Self {
            support,
            parameter_ranges: [
                FiniteVector::new(parameter_ranges[0]).ok_or(ProceduralGeometryError::Payload(
                    "SubSurface.parameter_ranges is not finite",
                ))?,
                FiniteVector::new(parameter_ranges[1]).ok_or(ProceduralGeometryError::Payload(
                    "SubSurface.parameter_ranges is not finite",
                ))?,
            ],
        })
    }
    /// Return the support.
    pub fn support(&self) -> &SurfaceId {
        &self.support
    }
    /// Return the parameter ranges.
    pub fn parameter_ranges(&self) -> [FiniteVector<2>; 2] {
        self.parameter_ranges
    }
}

impl TryFrom<SubSurfaceConstructionWire> for SubSurfaceConstruction {
    type Error = ProceduralGeometryError;
    fn try_from(wire: SubSurfaceConstructionWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.support, wire.parameter_ranges)
    }
}

/// Admitted taper surface parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "TaperSurfaceConstructionWire"))]
#[serde(try_from = "TaperSurfaceConstructionWire")]
pub struct TaperSurfaceConstruction {
    /// Base surface being tapered.
    support: SurfaceId,
    /// Reference curve on the support.
    reference: CurveId,
    /// UV curve on the support, absent for `nullbs`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_pcurve"
    )]
    pcurve: Option<PcurveGeometry>,
    /// Native taper parameter or draft magnitude.
    parameter: FiniteReal,
    /// Subtype-specific taper tail.
    taper: TaperSurfaceKind<FiniteReal, FiniteVector3>,
    /// Cache contract: the revision-gated form, or the legacy
    /// solved-cache tolerance this construction states instead. Absent: it
    /// states neither.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    cache: Option<CacheContract<RevisionSurfaceForm<Vec<bool>, FiniteReal>>>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct TaperSurfaceConstructionWire {
    /// Base surface being tapered.
    support: SurfaceId,
    /// Reference curve on the support.
    reference: CurveId,
    /// UV curve on the support, absent for `nullbs`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_pcurve"
    )]
    pcurve: Option<PcurveGeometry>,
    /// Native taper parameter or draft magnitude.
    parameter: f64,
    /// Subtype-specific taper tail.
    taper: TaperSurfaceKind,
    /// Cache contract: the revision-gated form, or the legacy
    /// solved-cache tolerance this construction states instead. Absent: it
    /// states neither.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    cache: Option<CacheContract<RevisionSurfaceForm>>,
}

impl TaperSurfaceConstruction {
    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: super::legacy_cache::ToleranceWrite,
    ) -> super::legacy_cache::RevisionCacheWrite {
        super::legacy_cache::write_revision_form_tolerance(
            self.cache
                .as_mut()
                .and_then(CacheContract::form_mut)
                .map(|form| &mut form.cache),
            write,
        )
    }

    /// Admit the construction parameters.
    pub fn try_new(
        support: SurfaceId,
        reference: CurveId,
        pcurve: Option<PcurveGeometry>,
        parameter: f64,
        taper: TaperSurfaceKind,
        cache: Option<CacheContract<RevisionSurfaceForm>>,
    ) -> Result<Self, ProceduralGeometryError> {
        const INVALID: ProceduralGeometryError =
            ProceduralGeometryError::Payload("taper surface parameter or subtype tail is invalid");
        let taper = taper.admit().ok_or(INVALID)?;
        let cache = cache
            .map(|cache| cache.admit_form(RevisionSurfaceForm::admit).ok_or(INVALID))
            .transpose()?;

        Ok(Self {
            support,
            reference,
            pcurve,
            parameter: FiniteReal::new(parameter).ok_or(ProceduralGeometryError::Payload(
                "Taper.parameter is not finite",
            ))?,
            taper,
            cache,
        })
    }
    /// Return the support.
    pub fn support(&self) -> &SurfaceId {
        &self.support
    }
    /// Return the reference.
    pub fn reference(&self) -> &CurveId {
        &self.reference
    }
    /// Return the pcurve.
    pub fn pcurve(&self) -> &Option<PcurveGeometry> {
        &self.pcurve
    }
    /// Return the parameter.
    pub fn parameter(&self) -> FiniteReal {
        self.parameter
    }
    /// Return the taper.
    pub fn taper(&self) -> &TaperSurfaceKind<FiniteReal, FiniteVector3> {
        &self.taper
    }
    /// Return the revision form.
    pub fn revision_form(&self) -> Option<&RevisionSurfaceForm<Vec<bool>, FiniteReal>> {
        self.cache.as_ref().and_then(CacheContract::form)
    }
}

impl TryFrom<TaperSurfaceConstructionWire> for TaperSurfaceConstruction {
    type Error = ProceduralGeometryError;
    fn try_from(wire: TaperSurfaceConstructionWire) -> Result<Self, Self::Error> {
        Self::try_new(
            wire.support,
            wire.reference,
            wire.pcurve,
            wire.parameter,
            wire.taper,
            wire.cache,
        )
    }
}

/// Admitted extrusion surface parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(with = "ExtrusionSurfaceConstructionWire")
)]
#[serde(try_from = "ExtrusionSurfaceConstructionWire")]
pub struct ExtrusionSurfaceConstruction {
    /// Curve swept along `direction` to form the surface.
    directrix: CurveId,
    /// Native source directrix parameter interval, when carried by the
    /// source. The neutral surface-carrier interval is in
    /// `ProceduralSurface::record_bounds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parameter_interval: Option<FiniteVector<2>>,
    /// Length-bearing sweep direction, in document length units.
    direction: FiniteVector3,
    /// Native model-space position following the sweep direction, when carried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_position: Option<FinitePoint3>,
    /// Cache contract: the revision-gated form, or the legacy
    /// solved-cache tolerance this construction states instead. Absent: it
    /// states neither.
    /// The directrix parameter interval is `parameter_interval`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    cache: Option<CacheContract<RevisionSurfaceForm<Vec<bool>, FiniteReal>>>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct ExtrusionSurfaceConstructionWire {
    /// Curve swept along `direction` to form the surface.
    directrix: CurveId,
    /// Native source directrix parameter interval, when carried by the
    /// source. The neutral surface-carrier interval is in
    /// `ProceduralSurface::record_bounds`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parameter_interval"
    )]
    parameter_interval: Option<[f64; 2]>,
    /// Length-bearing sweep direction, in document length units.
    direction: Vector3,
    /// Native model-space position following the sweep direction, when carried.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_position"
    )]
    native_position: Option<Point3>,
    /// Cache contract: the revision-gated form, or the legacy
    /// solved-cache tolerance this construction states instead. Absent: it
    /// states neither.
    /// The directrix parameter interval is `parameter_interval`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    cache: Option<CacheContract<RevisionSurfaceForm>>,
}

impl ExtrusionSurfaceConstruction {
    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: super::legacy_cache::ToleranceWrite,
    ) -> super::legacy_cache::RevisionCacheWrite {
        super::legacy_cache::write_revision_form_tolerance(
            self.cache
                .as_mut()
                .and_then(CacheContract::form_mut)
                .map(|form| &mut form.cache),
            write,
        )
    }

    /// Admit the construction parameters.
    pub fn try_new(
        directrix: CurveId,
        parameter_interval: Option<[f64; 2]>,
        direction: Vector3,
        native_position: Option<Point3>,
        cache: Option<CacheContract<RevisionSurfaceForm>>,
    ) -> Result<Self, ProceduralGeometryError> {
        let cache = cache
            .map(|cache| {
                cache.admit_form(RevisionSurfaceForm::admit).ok_or(
                    ProceduralGeometryError::Payload("Extrusion.cache is invalid"),
                )
            })
            .transpose()?;
        Ok(Self {
            directrix,
            parameter_interval: parameter_interval
                .map(|range| {
                    FiniteVector::new(range).ok_or(ProceduralGeometryError::Payload(
                        "Extrusion.parameter_interval is not finite",
                    ))
                })
                .transpose()?,
            direction: FiniteVector3::new(direction).ok_or(ProceduralGeometryError::Payload(
                "Extrusion.direction is not finite",
            ))?,
            native_position: native_position
                .map(|point| {
                    FinitePoint3::new(point).ok_or(ProceduralGeometryError::Payload(
                        "Extrusion.native_position is not finite",
                    ))
                })
                .transpose()?,
            cache,
        })
    }
    /// Build the construction with a legacy cache contract from admitted
    /// parts. The interval, direction and position types state finiteness,
    /// and a legacy cache contract has no condition of its own, so nothing is
    /// checked.
    #[must_use]
    pub fn legacy(
        directrix: CurveId,
        parameter_interval: Option<FiniteVector<2>>,
        direction: FiniteVector3,
        native_position: Option<FinitePoint3>,
        cache: Option<LegacyCache>,
    ) -> Self {
        Self {
            directrix,
            parameter_interval,
            direction,
            native_position,
            cache: cache.map(|cache| CacheContract::Legacy { cache }),
        }
    }
    /// Return the directrix.
    pub fn directrix(&self) -> &CurveId {
        &self.directrix
    }
    /// Return the parameter interval.
    pub fn parameter_interval(&self) -> Option<FiniteVector<2>> {
        self.parameter_interval
    }
    /// Return the direction.
    pub fn direction(&self) -> &FiniteVector3 {
        &self.direction
    }
    /// Replace the direction and keep every other admitted field. A finite
    /// direction is the whole direction condition, so nothing is checked.
    pub fn set_direction(&mut self, direction: FiniteVector3) {
        self.direction = direction;
    }
    /// Return the native position.
    pub fn native_position(&self) -> Option<FinitePoint3> {
        self.native_position
    }
    /// Replace the native position and keep every other admitted field. A
    /// finite position is the whole position condition, so nothing is
    /// checked.
    pub fn set_native_position(&mut self, native_position: Option<FinitePoint3>) {
        self.native_position = native_position;
    }
    /// Return the revision form.
    pub fn revision_form(&self) -> Option<&RevisionSurfaceForm<Vec<bool>, FiniteReal>> {
        self.cache.as_ref().and_then(CacheContract::form)
    }
}

impl TryFrom<ExtrusionSurfaceConstructionWire> for ExtrusionSurfaceConstruction {
    type Error = ProceduralGeometryError;
    fn try_from(wire: ExtrusionSurfaceConstructionWire) -> Result<Self, Self::Error> {
        Self::try_new(
            wire.directrix,
            wire.parameter_interval,
            wire.direction,
            wire.native_position,
            wire.cache,
        )
    }
}

const INVALID_REVOLUTION_AXIS: ProceduralGeometryError = ProceduralGeometryError::Payload(
    "revolution axis_origin and axis_direction must be finite, with unit axis_direction",
);

/// Admit a revolution axis: a point on the axis with finite coordinates and
/// a direction whose norm is within `1e-9` of one. Both revolution
/// constructions store the axis in this form.
pub(crate) fn admit_revolution_axis(
    origin: Point3,
    direction: Vector3,
) -> Result<(FinitePoint3, UnitVector3), ProceduralGeometryError> {
    let direction = UnitVector3::new(direction).ok_or(INVALID_REVOLUTION_AXIS)?;
    Ok((
        FinitePoint3::new(origin).ok_or(INVALID_REVOLUTION_AXIS)?,
        direction,
    ))
}

/// Admit a revolution axis from a source point and direction whose
/// coordinates are already finite. Only unit length remains to check.
pub fn admit_revolution_axis_from_parts(
    origin: FinitePoint3,
    direction: FiniteVector3,
) -> Result<(FinitePoint3, UnitVector3), ProceduralGeometryError> {
    let direction = UnitVector3::new(direction.get()).ok_or(INVALID_REVOLUTION_AXIS)?;
    Ok((origin, direction))
}

fn admit_revolution_interval(
    range: [f64; 2],
    message: &'static str,
) -> Result<IncreasingParameterInterval, ProceduralGeometryError> {
    IncreasingParameterInterval::new(range).ok_or(ProceduralGeometryError::Payload(message))
}

/// Admitted revolution surface parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(with = "RevolutionSurfaceConstructionWire")
)]
#[serde(try_from = "RevolutionSurfaceConstructionWire")]
pub struct RevolutionSurfaceConstruction {
    /// Curve revolved about the axis to form the surface.
    directrix: CurveId,
    /// A point on the revolution axis, with finite coordinates.
    axis_origin: FinitePoint3,
    /// Direction of the revolution axis, with norm within `1e-9` of one.
    axis_direction: UnitVector3,
    /// Angular start and end parameters, in radians.
    angular_interval: IncreasingParameterInterval,
    /// Surface-parameter interval that maps affinely to
    /// `angular_interval`. Absence means the surface parameter is already
    /// the revolution angle in radians.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    angular_parameter_interval: Option<IncreasingParameterInterval>,
    /// Native source directrix parameter start and end values, when
    /// carried by the source representation. The neutral surface-carrier
    /// interval is in `ProceduralSurface::record_bounds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parameter_interval: Option<IncreasingParameterInterval>,
    /// Whether the source parameter directions are transposed.
    transposed: bool,
    /// Cache contract: the revision-gated form, or the legacy
    /// solved-cache tolerance this construction states instead. Absent: it
    /// states neither.
    /// The profile curve's optional endpoints are `reference_endpoints`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    cache: Option<CacheContract<RevisionSurfaceForm<Vec<bool>, FiniteReal>>>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct RevolutionSurfaceConstructionWire {
    /// Curve revolved about the axis to form the surface.
    directrix: CurveId,
    /// A point on the revolution axis, with finite coordinates.
    axis_origin: Point3,
    /// Direction of the revolution axis, with norm within `1e-9` of one.
    axis_direction: Vector3,
    /// Angular start and end parameters, in radians.
    angular_interval: [f64; 2],
    /// Surface-parameter interval that maps affinely to
    /// `angular_interval`. Absence means the surface parameter is already
    /// the revolution angle in radians.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angular_parameter_interval"
    )]
    angular_parameter_interval: Option<[f64; 2]>,
    /// Native source directrix parameter start and end values, when
    /// carried by the source representation. The neutral surface-carrier
    /// interval is in `ProceduralSurface::record_bounds`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parameter_interval"
    )]
    parameter_interval: Option<[f64; 2]>,
    /// Whether the source parameter directions are transposed.
    transposed: bool,
    /// Cache contract: the revision-gated form, or the legacy
    /// solved-cache tolerance this construction states instead. Absent: it
    /// states neither.
    /// The profile curve's optional endpoints are `reference_endpoints`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    cache: Option<CacheContract<RevisionSurfaceForm>>,
}

impl RevolutionSurfaceConstruction {
    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: super::legacy_cache::ToleranceWrite,
    ) -> super::legacy_cache::RevisionCacheWrite {
        super::legacy_cache::write_revision_form_tolerance(
            self.cache
                .as_mut()
                .and_then(CacheContract::form_mut)
                .map(|form| &mut form.cache),
            write,
        )
    }

    /// Admit the construction parameters from raw intervals. The axis types
    /// state the axis contract. A refused cache form is reported first, then
    /// each refused interval with a refusal that names it.
    pub fn try_new(
        directrix: CurveId,
        (axis_origin, axis_direction): (FinitePoint3, UnitVector3),
        angular_interval: [f64; 2],
        angular_parameter_interval: Option<[f64; 2]>,
        parameter_interval: Option<[f64; 2]>,
        transposed: bool,
        cache: Option<CacheContract<RevisionSurfaceForm>>,
    ) -> Result<Self, ProceduralGeometryError> {
        let cache = cache
            .map(|cache| {
                cache.admit_form(RevisionSurfaceForm::admit).ok_or(
                    ProceduralGeometryError::Payload("revolution cache form is invalid"),
                )
            })
            .transpose()?;
        let angular_interval = admit_revolution_interval(
            angular_interval,
            "revolution angular_interval must be finite and strictly increasing",
        )?;
        let angular_parameter_interval = angular_parameter_interval
            .map(|range| {
                admit_revolution_interval(
                    range,
                    "revolution angular_parameter_interval must be finite and strictly increasing",
                )
            })
            .transpose()?;
        let parameter_interval = parameter_interval
            .map(|range| {
                admit_revolution_interval(
                    range,
                    "revolution parameter_interval must be finite and strictly increasing",
                )
            })
            .transpose()?;
        Ok(Self {
            directrix,
            axis_origin,
            axis_direction,
            angular_interval,
            angular_parameter_interval,
            parameter_interval,
            transposed,
            cache,
        })
    }

    /// Build the construction with a legacy cache contract from admitted
    /// parts. The axis and interval types state their contracts, and a legacy
    /// cache contract has no condition of its own, so nothing is checked.
    #[must_use]
    pub fn legacy(
        directrix: CurveId,
        (axis_origin, axis_direction): (FinitePoint3, UnitVector3),
        angular_interval: IncreasingParameterInterval,
        angular_parameter_interval: Option<IncreasingParameterInterval>,
        parameter_interval: Option<IncreasingParameterInterval>,
        transposed: bool,
        cache: Option<LegacyCache>,
    ) -> Self {
        Self {
            directrix,
            axis_origin,
            axis_direction,
            angular_interval,
            angular_parameter_interval,
            parameter_interval,
            transposed,
            cache: cache.map(|cache| CacheContract::Legacy { cache }),
        }
    }
    /// Return the directrix.
    pub fn directrix(&self) -> &CurveId {
        &self.directrix
    }
    /// Return the admitted axis origin.
    #[must_use]
    pub const fn axis_origin(&self) -> FinitePoint3 {
        self.axis_origin
    }
    /// Replace the axis origin and keep every other admitted field.
    pub fn set_axis_origin(&mut self, axis_origin: FinitePoint3) {
        self.axis_origin = axis_origin;
    }
    /// Replace the axis direction, keeping the admitted unit length.
    pub fn set_axis_direction(&mut self, axis_direction: UnitVector3) {
        self.axis_direction = axis_direction;
    }
    /// Return the admitted unit axis direction. A caller that passes it on
    /// keeps the unit-length guarantee and performs no new admission.
    pub const fn axis_direction(&self) -> UnitVector3 {
        self.axis_direction
    }
    /// Return the admitted angular interval. A caller that passes it on
    /// keeps the finite strictly increasing guarantee and performs no new
    /// admission.
    pub const fn angular_interval(&self) -> IncreasingParameterInterval {
        self.angular_interval
    }
    /// Return the admitted angular parameter interval, with the guarantee of
    /// [`Self::angular_interval`].
    pub const fn angular_parameter_interval(&self) -> Option<IncreasingParameterInterval> {
        self.angular_parameter_interval
    }
    /// Return the admitted parameter interval, with the guarantee of
    /// [`Self::angular_interval`].
    pub const fn parameter_interval(&self) -> Option<IncreasingParameterInterval> {
        self.parameter_interval
    }
    /// Return the transposed.
    pub fn transposed(&self) -> &bool {
        &self.transposed
    }
    /// Return the revision form.
    pub fn revision_form(&self) -> Option<&RevisionSurfaceForm<Vec<bool>, FiniteReal>> {
        self.cache.as_ref().and_then(CacheContract::form)
    }
}

impl TryFrom<RevolutionSurfaceConstructionWire> for RevolutionSurfaceConstruction {
    type Error = ProceduralGeometryError;
    fn try_from(wire: RevolutionSurfaceConstructionWire) -> Result<Self, Self::Error> {
        Self::try_new(
            wire.directrix,
            admit_revolution_axis(wire.axis_origin, wire.axis_direction)?,
            wire.angular_interval,
            wire.angular_parameter_interval,
            wire.parameter_interval,
            wire.transposed,
            wire.cache,
        )
    }
}

/// Admitted offset surface parameters.
///
/// `asm` is present only when a reader took an ASM offset record. A fit
/// tolerance stated without that record is `cache`. Stating both is refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "OffsetSurfaceConstructionWire"))]
#[serde(try_from = "OffsetSurfaceConstructionWire")]
pub struct OffsetSurfaceConstruction {
    /// Surface this surface is offset from.
    support: SurfaceId,
    /// Signed offset distance, in document length units.
    distance: FiniteReal,
    /// Whether a B-spline support continues outside its active knot rectangle
    /// in its boundary tangent planes. `true`: each parameter outside the
    /// rectangle is clamped to the nearest boundary value, and the support is
    /// `S(u, v) = S(uc, vc) + (u - uc) Su(uc, vc) + (v - vc) Sv(uc, vc)` with
    /// the normal of `(uc, vc)`. `false`: the source states that the support
    /// does not continue. Absent: the source states neither.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_linear_support_extension"
    )]
    linear_support_extension: Option<bool>,
    /// Solved-cache fit contract stated apart from an ASM offset record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cache"
    )]
    cache: Option<LegacyCache>,
    /// ASM offset record, when a reader took one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_offset_asm"
    )]
    asm: Option<OffsetAsm<FiniteReal>>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct OffsetSurfaceConstructionWire {
    /// Surface this surface is offset from.
    support: SurfaceId,
    /// Signed offset distance, in document length units.
    distance: f64,
    /// Whether a B-spline support continues outside its active knot rectangle
    /// in its boundary tangent planes. `true`: each parameter outside the
    /// rectangle is clamped to the nearest boundary value, and the support is
    /// `S(u, v) = S(uc, vc) + (u - uc) Su(uc, vc) + (v - vc) Sv(uc, vc)` with
    /// the normal of `(uc, vc)`. `false`: the source states that the support
    /// does not continue. Absent: the source states neither.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_linear_support_extension"
    )]
    linear_support_extension: Option<bool>,
    /// Solved-cache fit contract stated apart from an ASM offset record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cache"
    )]
    cache: Option<LegacyCache>,
    /// ASM offset record, when a reader took one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_offset_asm"
    )]
    asm: Option<OffsetAsm>,
}

impl OffsetSurfaceConstruction {
    /// Replace the support identity.
    pub fn set_support(&mut self, support: SurfaceId) {
        self.support = support;
    }
    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: super::legacy_cache::ToleranceWrite,
    ) -> super::legacy_cache::RevisionCacheWrite {
        super::legacy_cache::write_revision_form_tolerance(
            match &mut self.asm {
                Some(OffsetAsm::Revision { form }) => Some(&mut form.cache),
                _ => None,
            },
            write,
        )
    }

    /// Admit an offset that states an ASM record.
    pub fn try_new(
        support: SurfaceId,
        distance: f64,
        asm: OffsetAsm,
    ) -> Result<Self, ProceduralGeometryError> {
        let asm = asm
            .admit()
            .ok_or(ProceduralGeometryError::Payload("Offset.asm is invalid"))?;
        Ok(Self {
            support,
            distance: FiniteReal::new(distance).ok_or(ProceduralGeometryError::Payload(
                "Offset.distance is not finite",
            ))?,
            linear_support_extension: None,
            cache: None,
            asm: Some(asm),
        })
    }

    /// An offset whose source stated no ASM record and no fit tolerance.
    #[must_use]
    pub const fn neutral(support: SurfaceId, distance: FiniteReal) -> Self {
        Self {
            support,
            distance,
            linear_support_extension: None,
            cache: None,
            asm: None,
        }
    }

    /// State whether the support continues in its boundary tangent planes.
    #[must_use]
    pub const fn with_linear_support_extension(mut self, continues: bool) -> Self {
        self.linear_support_extension = Some(continues);
        self
    }
    /// Return the support.
    pub fn support(&self) -> &SurfaceId {
        &self.support
    }
    /// Return the distance.
    pub fn distance(&self) -> FiniteReal {
        self.distance
    }
    /// Return the ASM record, when one was stated.
    pub fn asm(&self) -> Option<&OffsetAsm<FiniteReal>> {
        self.asm.as_ref()
    }
    /// Return whether the support continues in its boundary tangent planes,
    /// when the source states it.
    pub fn linear_support_extension(&self) -> Option<bool> {
        self.linear_support_extension
    }
}

impl TryFrom<OffsetSurfaceConstructionWire> for OffsetSurfaceConstruction {
    type Error = ProceduralGeometryError;
    fn try_from(wire: OffsetSurfaceConstructionWire) -> Result<Self, Self::Error> {
        if wire.cache.is_some() && wire.asm.is_some() {
            return Err(ProceduralGeometryError::Payload(
                "an offset states a fit tolerance and an ASM form",
            ));
        }
        let asm = wire
            .asm
            .map(|asm| {
                asm.admit()
                    .ok_or(ProceduralGeometryError::Payload("Offset.asm is invalid"))
            })
            .transpose()?;
        Ok(Self {
            support: wire.support,
            distance: FiniteReal::new(wire.distance).ok_or(ProceduralGeometryError::Payload(
                "Offset.distance is not finite",
            ))?,
            linear_support_extension: wire.linear_support_extension,
            cache: wire.cache,
            asm,
        })
    }
}

/// Admitted subset surface parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "SubsetSurfaceConstructionWire"))]
#[serde(try_from = "SubsetSurfaceConstructionWire")]
pub struct SubsetSurfaceConstruction {
    /// Surface being restricted.
    support: SurfaceId,
    /// U and V parameter endpoints in the support parameterization.
    ///
    /// The endpoint order is significant for cyclic and reversed
    /// trims. A producer that does not carry direction metadata may
    /// leave the sense fields absent and use increasing endpoints.
    parameter_ranges: [DirectedParameterRange; 2],
    /// Whether the trimmed surface U direction agrees with the support.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_subset_surface_construction_u_sense"
    )]
    u_sense: Option<bool>,
    /// Whether the trimmed surface V direction agrees with the support.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_subset_surface_construction_v_sense"
    )]
    v_sense: Option<bool>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cache"
    )]
    cache: Option<LegacyCache>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct SubsetSurfaceConstructionWire {
    /// Surface being restricted.
    support: SurfaceId,
    /// U and V parameter endpoints in the support parameterization.
    ///
    /// The endpoint order is significant for cyclic and reversed
    /// trims. A producer that does not carry direction metadata may
    /// leave the sense fields absent and use increasing endpoints.
    parameter_ranges: [[f64; 2]; 2],
    /// Whether the trimmed surface U direction agrees with the support.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_subset_surface_construction_u_sense"
    )]
    u_sense: Option<bool>,
    /// Whether the trimmed surface V direction agrees with the support.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_subset_surface_construction_v_sense"
    )]
    v_sense: Option<bool>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(default, deserialize_with = "deserialize_cache")]
    cache: Option<LegacyCache>,
}

impl SubsetSurfaceConstruction {
    /// Admit the construction parameters.
    pub fn try_new(
        support: SurfaceId,
        parameter_ranges: [[f64; 2]; 2],
        u_sense: Option<bool>,
        v_sense: Option<bool>,
        cache: Option<LegacyCache>,
    ) -> Result<Self, ProceduralGeometryError> {
        let parameter_ranges = [
            DirectedParameterRange::new(parameter_ranges[0]).map_err(|_| {
                ProceduralGeometryError::Payload(
                    "surface subset ranges are not finite and non-zero",
                )
            })?,
            DirectedParameterRange::new(parameter_ranges[1]).map_err(|_| {
                ProceduralGeometryError::Payload(
                    "surface subset ranges are not finite and non-zero",
                )
            })?,
        ];
        Ok(Self::from_parts(
            support,
            parameter_ranges,
            u_sense,
            v_sense,
            cache,
        ))
    }

    /// Build a subset from admitted directed ranges.
    pub fn from_parts(
        support: SurfaceId,
        parameter_ranges: [DirectedParameterRange; 2],
        u_sense: Option<bool>,
        v_sense: Option<bool>,
        cache: Option<LegacyCache>,
    ) -> Self {
        Self {
            support,
            parameter_ranges,
            u_sense,
            v_sense,
            cache,
        }
    }
    /// Return the support.
    pub fn support(&self) -> &SurfaceId {
        &self.support
    }
    /// Return the parameter ranges.
    pub fn parameter_ranges(&self) -> [DirectedParameterRange; 2] {
        self.parameter_ranges
    }
    /// Return the u sense.
    pub fn u_sense(&self) -> &Option<bool> {
        &self.u_sense
    }
    /// Return the v sense.
    pub fn v_sense(&self) -> &Option<bool> {
        &self.v_sense
    }
}

impl TryFrom<SubsetSurfaceConstructionWire> for SubsetSurfaceConstruction {
    type Error = ProceduralGeometryError;
    fn try_from(wire: SubsetSurfaceConstructionWire) -> Result<Self, Self::Error> {
        Self::try_new(
            wire.support,
            wire.parameter_ranges,
            wire.u_sense,
            wire.v_sense,
            wire.cache,
        )
    }
}

/// Admitted parallel offset surface parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(with = "ParallelOffsetSurfaceConstructionWire")
)]
#[serde(try_from = "ParallelOffsetSurfaceConstructionWire")]
pub struct ParallelOffsetSurfaceConstruction {
    /// Surface being offset.
    support: SurfaceId,
    /// Signed offset distance.
    distance: FiniteReal,
    /// Whether the source classifies the result as self-intersecting.
    #[serde(skip_serializing_if = "Option::is_none")]
    self_intersect: Option<bool>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct ParallelOffsetSurfaceConstructionWire {
    /// Surface being offset.
    support: SurfaceId,
    /// Signed offset distance.
    distance: f64,
    /// Whether the source classifies the result as self-intersecting.
    #[serde(default, deserialize_with = "deserialize_self_intersect")]
    self_intersect: Option<bool>,
}

impl ParallelOffsetSurfaceConstruction {
    /// Admit the construction parameters.
    pub fn try_new(
        support: SurfaceId,
        distance: f64,
        self_intersect: Option<bool>,
    ) -> Result<Self, ProceduralGeometryError> {
        Ok(Self {
            support,
            distance: FiniteReal::new(distance).ok_or(ProceduralGeometryError::Payload(
                "ParallelOffset.distance is not finite",
            ))?,
            self_intersect,
        })
    }
    /// Return the support.
    pub fn support(&self) -> &SurfaceId {
        &self.support
    }
    /// Return the distance.
    pub fn distance(&self) -> FiniteReal {
        self.distance
    }
    /// Return the self intersect.
    pub fn self_intersect(&self) -> &Option<bool> {
        &self.self_intersect
    }
}

impl TryFrom<ParallelOffsetSurfaceConstructionWire> for ParallelOffsetSurfaceConstruction {
    type Error = ProceduralGeometryError;
    fn try_from(wire: ParallelOffsetSurfaceConstructionWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.support, wire.distance, wire.self_intersect)
    }
}

/// Admitted unbounded linear sweep parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(with = "LinearSweepSurfaceConstructionWire")
)]
#[serde(try_from = "LinearSweepSurfaceConstructionWire")]
pub struct LinearSweepSurfaceConstruction {
    /// Curve swept along `direction`.
    directrix: CurveId,
    /// Length-bearing sweep vector.
    direction: DirectionAboveEpsilon,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct LinearSweepSurfaceConstructionWire {
    /// Curve swept along `direction`.
    directrix: CurveId,
    /// Length-bearing sweep vector.
    direction: Vector3,
}

impl LinearSweepSurfaceConstruction {
    /// Admit the construction parameters.
    pub fn try_new(
        directrix: CurveId,
        direction: Vector3,
    ) -> Result<Self, ProceduralGeometryError> {
        let direction = DirectionAboveEpsilon::new(direction).ok_or(
            ProceduralGeometryError::Payload("invalid linear-sweep direction"),
        )?;
        Ok(Self {
            directrix,
            direction,
        })
    }
    /// Return the directrix.
    pub fn directrix(&self) -> &CurveId {
        &self.directrix
    }
    /// Return the direction.
    pub fn direction(&self) -> &DirectionAboveEpsilon {
        &self.direction
    }
    /// Replace the admitted sweep direction while preserving its directrix.
    pub fn set_direction(&mut self, direction: DirectionAboveEpsilon) {
        self.direction = direction;
    }
    /// Replace the directrix while preserving the sweep direction.
    pub fn set_directrix(&mut self, directrix: CurveId) {
        self.directrix = directrix;
    }
}

impl TryFrom<LinearSweepSurfaceConstructionWire> for LinearSweepSurfaceConstruction {
    type Error = ProceduralGeometryError;
    fn try_from(wire: LinearSweepSurfaceConstructionWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.directrix, wire.direction)
    }
}

/// Admitted full axis revolution parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(with = "AxisRevolutionSurfaceConstructionWire")
)]
#[serde(try_from = "AxisRevolutionSurfaceConstructionWire")]
pub struct AxisRevolutionSurfaceConstruction {
    /// Curve revolved about the axis.
    directrix: CurveId,
    /// Point on the revolution axis.
    axis_origin: FinitePoint3,
    /// Unit revolution-axis direction.
    axis_direction: UnitVector3,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct AxisRevolutionSurfaceConstructionWire {
    /// Curve revolved about the axis.
    directrix: CurveId,
    /// Point on the revolution axis.
    axis_origin: Point3,
    /// Unit revolution-axis direction.
    axis_direction: Vector3,
}

impl AxisRevolutionSurfaceConstruction {
    /// Build a construction from an admitted axis point and unit direction.
    pub fn from_parts(
        directrix: CurveId,
        axis_origin: FinitePoint3,
        axis_direction: UnitVector3,
    ) -> Self {
        Self {
            directrix,
            axis_origin,
            axis_direction,
        }
    }
    /// Admit the construction parameters.
    pub fn try_new(
        directrix: CurveId,
        axis_origin: Point3,
        axis_direction: Vector3,
    ) -> Result<Self, ProceduralGeometryError> {
        let (axis_origin, axis_direction) = admit_revolution_axis(axis_origin, axis_direction)?;
        Ok(Self::from_parts(directrix, axis_origin, axis_direction))
    }
    /// Return the directrix.
    pub fn directrix(&self) -> &CurveId {
        &self.directrix
    }
    /// Return the admitted axis origin.
    #[must_use]
    pub const fn axis_origin(&self) -> FinitePoint3 {
        self.axis_origin
    }
    /// Replace the axis origin and keep the admitted directrix and direction.
    pub fn set_axis_origin(&mut self, axis_origin: FinitePoint3) {
        self.axis_origin = axis_origin;
    }
    /// Replace the axis direction, keeping the admitted unit length.
    pub fn set_axis_direction(&mut self, axis_direction: UnitVector3) {
        self.axis_direction = axis_direction;
    }
    /// Return the admitted unit axis direction. A caller that passes it on
    /// keeps the unit-length guarantee and performs no new admission.
    pub const fn axis_direction(&self) -> UnitVector3 {
        self.axis_direction
    }
}

impl TryFrom<AxisRevolutionSurfaceConstructionWire> for AxisRevolutionSurfaceConstruction {
    type Error = ProceduralGeometryError;
    fn try_from(wire: AxisRevolutionSurfaceConstructionWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.directrix, wire.axis_origin, wire.axis_direction)
    }
}

/// Admitted ordered curve sum parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "SumSurfaceConstructionWire"))]
#[serde(try_from = "SumSurfaceConstructionWire")]
pub struct SumSurfaceConstruction {
    /// First curve, varying in the first surface parameter.
    first: CurveId,
    /// Second curve, varying in the second surface parameter.
    second: CurveId,
    /// Surface base point.
    basepoint: FiniteVector3,
    /// Cache contract: the revision-gated form, or the legacy
    /// solved-cache tolerance this construction states instead. Absent: it
    /// states neither.
    /// The first curve's optional endpoints are `reference_endpoints`
    /// and the second curve's are `second_endpoints`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    cache: Option<CacheContract<RevisionSurfaceForm<Vec<bool>, FiniteReal>>>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct SumSurfaceConstructionWire {
    /// First curve, varying in the first surface parameter.
    first: CurveId,
    /// Second curve, varying in the second surface parameter.
    second: CurveId,
    /// Surface base point.
    basepoint: Vector3,
    /// Cache contract: the revision-gated form, or the legacy
    /// solved-cache tolerance this construction states instead. Absent: it
    /// states neither.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    cache: Option<CacheContract<RevisionSurfaceForm>>,
}

impl SumSurfaceConstruction {
    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: super::legacy_cache::ToleranceWrite,
    ) -> super::legacy_cache::RevisionCacheWrite {
        super::legacy_cache::write_revision_form_tolerance(
            self.cache
                .as_mut()
                .and_then(CacheContract::form_mut)
                .map(|form| &mut form.cache),
            write,
        )
    }

    /// Admit the construction parameters.
    pub fn try_new(
        first: CurveId,
        second: CurveId,
        basepoint: Vector3,
        cache: Option<CacheContract<RevisionSurfaceForm>>,
    ) -> Result<Self, ProceduralGeometryError> {
        let cache = cache
            .map(|cache| {
                cache.admit_form(RevisionSurfaceForm::admit).ok_or(
                    ProceduralGeometryError::Payload("sum cache form is invalid"),
                )
            })
            .transpose()?;
        Ok(Self {
            first,
            second,
            basepoint: FiniteVector3::new(basepoint).ok_or(ProceduralGeometryError::Payload(
                "sum basepoint must be finite",
            ))?,
            cache,
        })
    }
    /// Return the first curve.
    pub fn first(&self) -> &CurveId {
        &self.first
    }
    /// Return the second curve.
    pub fn second(&self) -> &CurveId {
        &self.second
    }
    /// Return the basepoint.
    pub fn basepoint(&self) -> &FiniteVector3 {
        &self.basepoint
    }
    /// Replace the basepoint and keep every other admitted field. A finite
    /// basepoint is the whole basepoint condition, so nothing is checked.
    pub fn set_basepoint(&mut self, basepoint: FiniteVector3) {
        self.basepoint = basepoint;
    }
    /// Return the revision form.
    pub fn revision_form(&self) -> Option<&RevisionSurfaceForm<Vec<bool>, FiniteReal>> {
        self.cache.as_ref().and_then(CacheContract::form)
    }
}

impl TryFrom<SumSurfaceConstructionWire> for SumSurfaceConstruction {
    type Error = ProceduralGeometryError;
    fn try_from(wire: SumSurfaceConstructionWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.first, wire.second, wire.basepoint, wire.cache)
    }
}

/// Admitted exact surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "ExactSurfacePayloadWire"))]
#[serde(try_from = "ExactSurfacePayloadWire")]
pub struct ExactSurfacePayload {
    /// Active U and V parameter rectangle of the spline.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parameter_ranges"
    )]
    parameter_ranges: Option<[[FiniteReal; 2]; 2]>,
    /// Solved-cache fit contract stated apart from an ASM record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cache"
    )]
    cache: Option<LegacyCache>,
    /// ASM exact-spline record, when a reader took one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_exact_asm"
    )]
    asm: Option<ExactSpline<FiniteReal>>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct ExactSurfacePayloadWire {
    /// Active U and V parameter rectangle of the spline, each an ordered
    /// `[lo, hi]` pair. Absent where `asm` is a revision record, which states
    /// its own intervals; required elsewhere.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parameter_ranges"
    )]
    parameter_ranges: Option<[[f64; 2]; 2]>,
    /// Solved-cache fit contract stated apart from an ASM record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cache"
    )]
    cache: Option<LegacyCache>,
    /// ASM exact-spline record, when a reader took one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_exact_asm"
    )]
    asm: Option<ExactSpline>,
}
impl ExactSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        parameter_ranges: Option<[[f64; 2]; 2]>,
        asm: Option<ExactSpline>,
    ) -> Result<Self, ProceduralGeometryError> {
        const INVALID: ProceduralGeometryError =
            ProceduralGeometryError::Payload("exact spline surface parameter fields are invalid");
        let revision = matches!(asm, Some(ExactSpline::Revision { .. }));
        let parameter_ranges = match parameter_ranges {
            Some(ranges) if !revision => Some(
                FiniteReal::grid(ranges)
                    .filter(|ranges| ranges.iter().all(ordered))
                    .ok_or(INVALID)?,
            ),
            None if revision => None,
            Some(_) | None => return Err(INVALID),
        };
        Ok(Self {
            parameter_ranges,
            cache: None,
            asm: asm.map(|asm| asm.admit().ok_or(INVALID)).transpose()?,
        })
    }

    /// Build a construction from admitted U and V parameter intervals, with no
    /// ASM record.
    #[must_use]
    pub fn from_intervals(u: IncreasingParameterInterval, v: IncreasingParameterInterval) -> Self {
        Self {
            parameter_ranges: Some([u.finite_endpoints(), v.finite_endpoints()]),
            cache: None,
            asm: None,
        }
    }
    /// Return the active U and V parameter rectangle. A revision ASM record
    /// states intervals in its place.
    pub fn parameter_ranges(&self) -> Option<[[FiniteReal; 2]; 2]> {
        self.parameter_ranges
    }
    /// Return the ASM record, when one was stated.
    pub fn asm(&self) -> Option<&ExactSpline<FiniteReal>> {
        self.asm.as_ref()
    }
}
impl TryFrom<ExactSurfacePayloadWire> for ExactSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: ExactSurfacePayloadWire) -> Result<Self, Self::Error> {
        if wire.cache.is_some() && wire.asm.is_some() {
            return Err(ProceduralGeometryError::Payload(
                "an exact spline states a fit tolerance and an ASM record",
            ));
        }
        Ok(Self {
            cache: wire.cache,
            ..Self::try_new(wire.parameter_ranges, wire.asm)?
        })
    }
}

/// Admitted compound surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "CompoundSurfacePayloadWire"))]
#[serde(try_from = "CompoundSurfacePayloadWire")]
pub struct CompoundSurfacePayload {
    components: Vec<CompoundComponent<SurfaceId, FiniteReal>>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cache"
    )]
    cache: Option<LegacyCache>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct CompoundSurfacePayloadWire {
    /// Component surfaces in construction order.
    components: Vec<CompoundComponent<SurfaceId>>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(default, deserialize_with = "deserialize_cache")]
    cache: Option<LegacyCache>,
}
impl CompoundSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        components: Vec<CompoundComponent<SurfaceId>>,
        cache: Option<LegacyCache>,
    ) -> Result<Self, ProceduralGeometryError> {
        let components = components
            .into_iter()
            .map(CompoundComponent::admit)
            .collect::<Option<Vec<_>>>()
            .ok_or(ProceduralGeometryError::Payload(
                "compound surface parameters and components are inconsistent",
            ))?;
        Ok(Self { components, cache })
    }
    /// Return the components.
    pub fn components(&self) -> &Vec<CompoundComponent<SurfaceId, FiniteReal>> {
        &self.components
    }
}
impl TryFrom<CompoundSurfacePayloadWire> for CompoundSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: CompoundSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.components, wire.cache)
    }
}

/// Closure of a loft surface in one parameter direction.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(bound = "R: JsonSchema + Serialize"))]
pub enum LoftClosure<R = f64> {
    /// The surface is open.
    Open {},
    /// The surface is closed.
    Closed {
        /// Parameter interval of the closed direction, an ordered `[lo, hi]`
        /// pair. A null bound is one the record leaves open. Stated by a
        /// revision record only.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_closure_interval"
        )]
        interval: Option<[Option<R>; 2]>,
    },
    /// The surface is closed and its parameter is periodic.
    Periodic {},
}

/// ASM loft record, filled only by a reader of one. Every pair is U, then V.
// A source states raw scalars; a `LoftSurfacePayload` holds the admitted
// record, whose scalars are `FiniteReal` values.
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
pub enum LoftLayout<R = f64> {
    /// Pre-revision loft record.
    Legacy {
        /// Ordered U and V parameter intervals.
        ranges: [[R; 2]; 2],
        /// Closure of the U and V directions, with no interval.
        closures: [LoftClosure<R>; 2],
        /// ASM singularity codes of the U and V directions.
        singularities: [i64; 2],
        /// ASM loft mode code.
        mode: i64,
        /// Native bridge tokens in source order.
        bridge: Vec<LoftBridgeToken<R>>,
        /// Solved-cache fit contract, absent when the record states none.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_cache"
        )]
        cache: Option<LegacyCache>,
    },
    /// Revision-gated loft record. It holds no singularity codes, mode or
    /// bridge.
    Revision {
        /// Closure of the U and V directions. A closed direction states its
        /// interval. The record does not state whether it is periodic.
        closures: [LoftClosure<R>; 2],
        /// Revision-gated form.
        form: Box<LoftRevisionForm<R>>,
    },
}

/// Admitted loft surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "LoftSurfacePayloadWire"))]
#[serde(try_from = "LoftSurfacePayloadWire")]
pub struct LoftSurfacePayload {
    sections: [LoftSection<FiniteReal, FiniteVector3>; 2],

    layout: LoftLayout<FiniteReal>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct LoftSurfacePayloadWire {
    /// The two loft sections.
    sections: [LoftSection; 2],

    /// ASM loft record.
    layout: LoftLayout,
}
impl LoftSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        sections: [LoftSection; 2],
        layout: LoftLayout,
    ) -> Result<Self, ProceduralGeometryError> {
        let [first, second] = sections;
        let (Some(first), Some(second), Some(layout)) = (
            first.admit(),
            second.admit(),
            layout.admit().filter(|layout| match layout {
                LoftLayout::Legacy {
                    ranges, closures, ..
                } => {
                    ranges.iter().all(ordered)
                        && closures.iter().all(|closure| {
                            !matches!(closure, LoftClosure::Closed { interval: Some(_) })
                        })
                }
                LoftLayout::Revision { closures, .. } => {
                    closures.iter().all(|closure| match closure {
                        LoftClosure::Open {} => true,
                        // A reversed pair is the empty interval of an open
                        // direction.
                        LoftClosure::Closed {
                            interval: Some([Some(lower), Some(upper)]),
                        } => lower <= upper,
                        LoftClosure::Closed { interval } => interval.is_some(),
                        LoftClosure::Periodic {} => false,
                    })
                }
            }),
        ) else {
            return Err(ProceduralGeometryError::Payload(
                "loft construction payload is invalid",
            ));
        };
        Ok(Self {
            sections: [first, second],
            layout,
        })
    }
    /// Return the sections.
    pub fn sections(&self) -> &[LoftSection<FiniteReal, FiniteVector3>; 2] {
        &self.sections
    }
    /// Return the ASM loft record.
    pub fn layout(&self) -> &LoftLayout<FiniteReal> {
        &self.layout
    }
    /// Return the revision form.
    pub const fn revision_form(&self) -> Option<&LoftRevisionForm<FiniteReal>> {
        match &self.layout {
            LoftLayout::Revision { form, .. } => Some(form),
            LoftLayout::Legacy { .. } => None,
        }
    }
}
impl TryFrom<LoftSurfacePayloadWire> for LoftSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: LoftSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.sections, wire.layout)
    }
}

/// Admitted compound loft surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "CompoundLoftSurfacePayloadWire"))]
#[serde(try_from = "CompoundLoftSurfacePayloadWire")]
pub struct CompoundLoftSurfacePayload {
    construction: Box<CompoundLoftConstruction<FiniteReal, FiniteVector3>>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cache"
    )]
    cache: Option<LegacyCache>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct CompoundLoftSurfacePayloadWire {
    /// Compound loft construction.
    construction: Box<CompoundLoftConstruction>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(default, deserialize_with = "deserialize_cache")]
    cache: Option<LegacyCache>,
}
impl CompoundLoftSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        construction: CompoundLoftConstruction,
        cache: Option<LegacyCache>,
    ) -> Result<Self, ProceduralGeometryError> {
        let construction = construction
            .admit()
            .filter(|construction| match &construction.tail {
                CompoundLoftTail::Six {
                    parameter_range, ..
                } => ordered(parameter_range),
                CompoundLoftTail::Seven { .. } | CompoundLoftTail::Zero { .. } => true,
            })
            .ok_or(ProceduralGeometryError::Payload(
                "compound loft construction payload is invalid",
            ))?;
        Ok(Self {
            construction: Box::new(construction),
            cache,
        })
    }
    /// Return the construction.
    pub fn construction(&self) -> &CompoundLoftConstruction<FiniteReal, FiniteVector3> {
        &self.construction
    }
}
impl TryFrom<CompoundLoftSurfacePayloadWire> for CompoundLoftSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: CompoundLoftSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(*wire.construction, wire.cache)
    }
}

/// Admitted scaled compound loft surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(
    feature = "schema",
    schemars(with = "ScaledCompoundLoftSurfacePayloadWire")
)]
#[serde(try_from = "ScaledCompoundLoftSurfacePayloadWire")]
pub struct ScaledCompoundLoftSurfacePayload {
    construction: Box<ScaledCompoundLoftConstruction<FiniteReal, FiniteVector3>>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cache: Option<LegacyCache>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct ScaledCompoundLoftSurfacePayloadWire {
    /// Scaled compound loft construction.
    construction: Box<ScaledCompoundLoftConstruction>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(default, deserialize_with = "deserialize_cache")]
    cache: Option<LegacyCache>,
}
impl ScaledCompoundLoftSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        construction: Box<ScaledCompoundLoftConstruction>,
        cache: Option<LegacyCache>,
    ) -> Result<Self, ProceduralGeometryError> {
        let construction = (*construction)
            .admit()
            .filter(|construction| match &construction.shape {
                ScaledCompoundLoftShape::Full {} => true,
                ScaledCompoundLoftShape::None {
                    parameter_ranges, ..
                } => parameter_ranges.iter().all(ordered),
            })
            .ok_or(ProceduralGeometryError::Payload(
                "scaled compound loft construction payload is invalid",
            ))?;
        Ok(Self {
            construction: Box::new(construction),
            cache,
        })
    }
    /// Return the construction.
    pub fn construction(&self) -> &ScaledCompoundLoftConstruction<FiniteReal, FiniteVector3> {
        &self.construction
    }
}
impl TryFrom<ScaledCompoundLoftSurfacePayloadWire> for ScaledCompoundLoftSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: ScaledCompoundLoftSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.construction, wire.cache)
    }
}

/// Admitted law surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "LawSurfacePayloadWire"))]
#[serde(try_from = "LawSurfacePayloadWire")]
pub struct LawSurfacePayload {
    construction: Box<LawSurfaceConstruction<FiniteReal, FiniteVector3, FinitePoint3>>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct LawSurfacePayloadWire {
    /// Law surface construction.
    construction: Box<LawSurfaceConstruction>,
}
impl LawSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        construction: Box<LawSurfaceConstruction>,
    ) -> Result<Self, ProceduralGeometryError> {
        let construction = (*construction)
            .admit()
            .ok_or(ProceduralGeometryError::Payload(
                "law surface construction payload is invalid",
            ))?;
        Ok(Self {
            construction: Box::new(construction),
        })
    }
    /// Return the construction.
    pub fn construction(&self) -> &LawSurfaceConstruction<FiniteReal, FiniteVector3, FinitePoint3> {
        &self.construction
    }
}
impl TryFrom<LawSurfacePayloadWire> for LawSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: LawSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.construction)
    }
}

/// Admitted skin surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "SkinSurfacePayloadWire"))]
#[serde(try_from = "SkinSurfacePayloadWire")]
pub struct SkinSurfacePayload {
    construction: Box<SkinSurfaceConstruction<FiniteReal, FiniteVector3, FinitePoint3>>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cache"
    )]
    cache: Option<LegacyCache>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct SkinSurfacePayloadWire {
    /// Skin surface construction.
    construction: Box<SkinSurfaceConstruction>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(default, deserialize_with = "deserialize_cache")]
    cache: Option<LegacyCache>,
}
impl SkinSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        construction: Box<SkinSurfaceConstruction>,
        cache: Option<LegacyCache>,
    ) -> Result<Self, ProceduralGeometryError> {
        let construction = (*construction)
            .admit()
            .ok_or(ProceduralGeometryError::Payload(
                "skin surface construction payload is invalid",
            ))?;
        Ok(Self {
            construction: Box::new(construction),
            cache,
        })
    }
    /// Return the construction.
    pub fn construction(
        &self,
    ) -> &SkinSurfaceConstruction<FiniteReal, FiniteVector3, FinitePoint3> {
        &self.construction
    }
}
impl TryFrom<SkinSurfacePayloadWire> for SkinSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: SkinSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.construction, wire.cache)
    }
}

/// Admitted net surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "NetSurfacePayloadWire"))]
#[serde(try_from = "NetSurfacePayloadWire")]
pub struct NetSurfacePayload {
    construction: Box<NetSurfaceConstruction<FiniteReal, FiniteVector3, FinitePoint3>>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cache"
    )]
    cache: Option<LegacyCache>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct NetSurfacePayloadWire {
    /// Net surface construction.
    construction: Box<NetSurfaceConstruction>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(default, deserialize_with = "deserialize_cache")]
    cache: Option<LegacyCache>,
}
impl NetSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        construction: Box<NetSurfaceConstruction>,
        cache: Option<LegacyCache>,
    ) -> Result<Self, ProceduralGeometryError> {
        let construction = (*construction)
            .admit()
            .ok_or(ProceduralGeometryError::Payload(
                "net surface construction payload is invalid",
            ))?;
        Ok(Self {
            construction: Box::new(construction),
            cache,
        })
    }
    /// Return the construction.
    pub fn construction(&self) -> &NetSurfaceConstruction<FiniteReal, FiniteVector3, FinitePoint3> {
        &self.construction
    }
}
impl TryFrom<NetSurfacePayloadWire> for NetSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: NetSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.construction, wire.cache)
    }
}

/// Admitted sweep surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "SweepSurfacePayloadWire"))]
#[serde(try_from = "SweepSurfacePayloadWire")]
pub struct SweepSurfacePayload {
    profile: CurveId,

    spine: CurveId,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    native: Option<Box<SweepSurfaceConstruction<FiniteReal, FiniteVector3, FinitePoint3>>>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct SweepSurfacePayloadWire {
    /// Curve swept along the spine.
    profile: CurveId,

    /// Curve the profile follows.
    spine: CurveId,

    /// Native sweep construction, when the source carries one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native"
    )]
    native: Option<Box<SweepSurfaceConstruction>>,
}
impl SweepSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        profile: CurveId,
        spine: CurveId,
        native: Option<Box<SweepSurfaceConstruction>>,
    ) -> Result<Self, ProceduralGeometryError> {
        let native = match native {
            None => None,
            Some(construction) => Some(Box::new((*construction).admit().ok_or(
                ProceduralGeometryError::Payload("sweep surface construction payload is invalid"),
            )?)),
        };
        Ok(Self {
            profile,
            spine,
            native,
        })
    }
    /// Return the profile.
    pub fn profile(&self) -> &CurveId {
        &self.profile
    }
    /// Return the spine.
    pub fn spine(&self) -> &CurveId {
        &self.spine
    }
    /// Return the native.
    pub fn native(
        &self,
    ) -> &Option<Box<SweepSurfaceConstruction<FiniteReal, FiniteVector3, FinitePoint3>>> {
        &self.native
    }
}
impl TryFrom<SweepSurfacePayloadWire> for SweepSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: SweepSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.profile, wire.spine, wire.native)
    }
}

/// Admitted deformable surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "DeformableSurfacePayloadWire"))]
#[serde(try_from = "DeformableSurfacePayloadWire")]
pub struct DeformableSurfacePayload {
    construction: Box<DeformableSurfaceConstruction<FiniteReal, FiniteVector3, FinitePoint3>>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct DeformableSurfacePayloadWire {
    /// Deformable surface construction.
    construction: Box<DeformableSurfaceConstruction>,
}
impl DeformableSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        construction: Box<DeformableSurfaceConstruction>,
    ) -> Result<Self, ProceduralGeometryError> {
        let construction = (*construction)
            .admit()
            .ok_or(ProceduralGeometryError::Payload(
                "deformable surface construction payload is invalid",
            ))?;
        Ok(Self {
            construction: Box::new(construction),
        })
    }
    /// Return the construction.
    pub fn construction(
        &self,
    ) -> &DeformableSurfaceConstruction<FiniteReal, FiniteVector3, FinitePoint3> {
        &self.construction
    }
}
impl TryFrom<DeformableSurfacePayloadWire> for DeformableSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: DeformableSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.construction)
    }
}

/// Admitted G2 blend surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "G2BlendSurfacePayloadWire"))]
#[serde(try_from = "G2BlendSurfacePayloadWire")]
pub struct G2BlendSurfacePayload {
    construction: Box<G2BlendConstruction<FiniteReal, FiniteVector3>>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cache"
    )]
    cache: Option<LegacyCache>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct G2BlendSurfacePayloadWire {
    /// G2 blend construction.
    construction: Box<G2BlendConstruction>,
    /// Solved-cache fit contract this construction states itself.
    #[serde(default, deserialize_with = "deserialize_cache")]
    cache: Option<LegacyCache>,
}
impl G2BlendSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        construction: Box<G2BlendConstruction>,
        cache: Option<LegacyCache>,
    ) -> Result<Self, ProceduralGeometryError> {
        let construction = (*construction)
            .admit()
            .filter(|construction| construction.parameter_ranges.iter().all(ordered))
            .ok_or(ProceduralGeometryError::Payload(
                "G2 blend construction payload is invalid",
            ))?;
        Ok(Self {
            construction: Box::new(construction),
            cache,
        })
    }
    /// Return the construction.
    pub fn construction(&self) -> &G2BlendConstruction<FiniteReal, FiniteVector3> {
        &self.construction
    }
}
impl TryFrom<G2BlendSurfacePayloadWire> for G2BlendSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: G2BlendSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.construction, wire.cache)
    }
}

/// Admitted variable blend surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "VariableBlendSurfacePayloadWire"))]
#[serde(try_from = "VariableBlendSurfacePayloadWire")]
pub struct VariableBlendSurfacePayload {
    construction: Box<VariableBlendConstruction<FiniteReal, FiniteVector3, FinitePoint3>>,
    #[serde(skip)]
    slice_range: OrderedOptionalRange,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct VariableBlendSurfacePayloadWire {
    /// Variable blend construction.
    construction: Box<VariableBlendConstruction>,
}
impl VariableBlendSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        construction: Box<VariableBlendConstruction>,
    ) -> Result<Self, ProceduralGeometryError> {
        const INVALID: &str = "variable blend construction payload is invalid";
        let construction = (*construction)
            .admit()
            .ok_or(ProceduralGeometryError::Payload(INVALID))?;
        if !ordered(&construction.u_range) || !optional_ordered(&construction.post_range) {
            return Err(ProceduralGeometryError::Payload(INVALID));
        }
        let slice_range = OrderedOptionalRange::new(construction.slice_range)
            .ok_or(ProceduralGeometryError::Payload(INVALID))?;
        if construction
            .secondary_curve
            .as_ref()
            .is_some_and(|curve| !optional_ordered(&curve.parameter_range))
        {
            return Err(ProceduralGeometryError::Payload(INVALID));
        }
        Ok(Self {
            construction: Box::new(construction),
            slice_range,
        })
    }
    /// Return the construction.
    pub fn construction(
        &self,
    ) -> &VariableBlendConstruction<FiniteReal, FiniteVector3, FinitePoint3> {
        &self.construction
    }

    /// Return the admitted slice interval.
    pub(crate) fn slice_range(&self) -> OrderedOptionalRange {
        self.slice_range
    }
}
impl TryFrom<VariableBlendSurfacePayloadWire> for VariableBlendSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: VariableBlendSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.construction)
    }
}

/// Admitted vertex blend surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "VertexBlendSurfacePayloadWire"))]
#[serde(try_from = "VertexBlendSurfacePayloadWire")]
pub struct VertexBlendSurfacePayload {
    construction: Box<VertexBlendConstruction<FiniteReal, FiniteVector3, FinitePoint3>>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct VertexBlendSurfacePayloadWire {
    /// Vertex blend construction.
    construction: Box<VertexBlendConstruction>,
}
impl VertexBlendSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(construction: VertexBlendConstruction) -> Result<Self, ProceduralGeometryError> {
        let construction = construction
            .admit()
            .filter(|construction| {
                construction
                    .boundaries
                    .iter()
                    .all(|boundary| match &boundary.geometry {
                        VertexBlendBoundaryGeometry::Degenerate { normals, .. } => {
                            normals.iter().all(|normal| normal.norm() > f64::EPSILON)
                        }
                        VertexBlendBoundaryGeometry::Plane { normal, .. } => {
                            normal.norm() > f64::EPSILON
                        }
                        VertexBlendBoundaryGeometry::Circle { .. }
                        | VertexBlendBoundaryGeometry::Pcurve { .. } => true,
                    })
            })
            .ok_or(ProceduralGeometryError::Payload(
                "vertex blend construction payload is invalid",
            ))?;
        Ok(Self {
            construction: Box::new(construction),
        })
    }
    /// Return the construction.
    pub fn construction(
        &self,
    ) -> &VertexBlendConstruction<FiniteReal, FiniteVector3, FinitePoint3> {
        &self.construction
    }
}
impl TryFrom<VertexBlendSurfacePayloadWire> for VertexBlendSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: VertexBlendSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(*wire.construction)
    }
}

/// Optional finite interval endpoints, ordered when both are present.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OrderedOptionalRange([Option<FiniteReal>; 2]);

impl OrderedOptionalRange {
    fn new(endpoints: [Option<FiniteReal>; 2]) -> Option<Self> {
        optional_ordered(&endpoints).then_some(Self(endpoints))
    }

    pub(crate) fn endpoints(self) -> [Option<FiniteReal>; 2] {
        self.0
    }
}

/// Admitted blend surface construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "BlendSurfacePayloadWire"))]
#[serde(try_from = "BlendSurfacePayloadWire")]
pub struct BlendSurfacePayload {
    supports: [Option<BlendSupport>; 2],

    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_spine"
    )]
    spine: Option<CurveId>,

    radius: BlendRadiusLaw,

    cross_section: BlendCrossSection,

    /// Cache contract: the native rolling-ball construction, which states its
    /// own cache form, or the legacy solved-cache tolerance stated instead.
    /// Absent: it states neither.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    cache: Option<
        CacheContract<Box<RollingBallConstruction<FiniteReal, FiniteVector3, FinitePoint3>>>,
    >,

    #[serde(skip)]
    native_ranges: Option<[OrderedOptionalRange; 2]>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct BlendSurfacePayloadWire {
    /// Blend support sides.
    supports: [Option<BlendSupport>; 2],

    /// Spine curve, when the source resolves one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_spine"
    )]
    spine: Option<CurveId>,

    /// Blend radius law.
    radius: BlendRadiusLaw,

    /// Blend cross-section form.
    cross_section: BlendCrossSection,

    /// Cache contract: the native rolling-ball construction, which states its
    /// own cache form, or the legacy solved-cache tolerance stated instead.
    /// Absent: it states neither.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    cache: Option<CacheContract<Box<RollingBallConstruction>>>,
}
impl BlendSurfacePayload {
    /// Admit the construction parameters.
    pub fn try_new(
        supports: [Option<BlendSupport>; 2],
        spine: Option<CurveId>,
        radius: BlendRadiusLaw,
        cross_section: BlendCrossSection,
        cache: Option<CacheContract<Box<RollingBallConstruction>>>,
    ) -> Result<Self, ProceduralGeometryError> {
        let mut native_ranges = None;
        let cache = cache
            .map(|cache| {
                cache
                    .admit_form(|construction| {
                        let construction = (*construction).admit()?;
                        native_ranges = Some([
                            OrderedOptionalRange::new(construction.u_range)?,
                            OrderedOptionalRange::new(construction.v_range)?,
                        ]);
                        Some(Box::new(construction))
                    })
                    .ok_or(ProceduralGeometryError::Payload(
                        "rolling-ball blend construction payload is invalid",
                    ))
            })
            .transpose()?;
        Ok(Self {
            supports,
            spine,
            radius,
            cross_section,
            cache,
            native_ranges,
        })
    }
    /// Return the supports.
    pub fn supports(&self) -> &[Option<BlendSupport>; 2] {
        &self.supports
    }
    /// Return the spine.
    pub fn spine(&self) -> &Option<CurveId> {
        &self.spine
    }
    /// Return the radius.
    pub fn radius(&self) -> &BlendRadiusLaw {
        &self.radius
    }
    /// Return the cross section.
    pub fn cross_section(&self) -> &BlendCrossSection {
        &self.cross_section
    }
    /// Return the native.
    pub fn native(
        &self,
    ) -> Option<&RollingBallConstruction<FiniteReal, FiniteVector3, FinitePoint3>> {
        self.cache
            .as_ref()
            .and_then(CacheContract::form)
            .map(Box::as_ref)
    }

    /// Return the admitted U and V ranges of the native construction.
    pub(crate) fn native_ranges(&self) -> Option<[OrderedOptionalRange; 2]> {
        self.native_ranges
    }
}
impl TryFrom<BlendSurfacePayloadWire> for BlendSurfacePayload {
    type Error = ProceduralGeometryError;
    fn try_from(wire: BlendSurfacePayloadWire) -> Result<Self, Self::Error> {
        Self::try_new(
            wire.supports,
            wire.spine,
            wire.radius,
            wire.cross_section,
            wire.cache,
        )
    }
}

impl ExactSurfacePayload {
    pub(super) fn revision_cache(
        &self,
    ) -> Option<
        &super::revision_forms::RevisionCacheForm<
            super::revision_forms::RevisionSurfaceParameterization<FiniteReal>,
        >,
    > {
        match &self.asm {
            Some(ExactSpline::Revision { form, .. }) => Some(&form.cache),
            Some(ExactSpline::Legacy { .. }) | None => None,
        }
    }
    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: super::legacy_cache::ToleranceWrite,
    ) -> super::legacy_cache::RevisionCacheWrite {
        super::legacy_cache::write_revision_form_tolerance(
            match &mut self.asm {
                Some(ExactSpline::Revision { form, .. }) => Some(&mut form.cache),
                Some(ExactSpline::Legacy { .. }) | None => None,
            },
            write,
        )
    }
}

impl LoftSurfacePayload {
    pub(super) fn revision_cache(
        &self,
    ) -> Option<
        &super::revision_forms::RevisionCacheForm<
            super::revision_forms::RevisionSurfaceParameterization<FiniteReal>,
        >,
    > {
        match &self.layout {
            LoftLayout::Revision { form, .. } => Some(&form.cache),
            LoftLayout::Legacy { .. } => None,
        }
    }
    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: super::legacy_cache::ToleranceWrite,
    ) -> super::legacy_cache::RevisionCacheWrite {
        super::legacy_cache::write_revision_form_tolerance(
            match &mut self.layout {
                LoftLayout::Revision { form, .. } => Some(&mut form.cache),
                LoftLayout::Legacy { .. } => None,
            },
            write,
        )
    }
}

impl SweepSurfacePayload {
    pub(super) fn revision_cache(
        &self,
    ) -> Option<
        &super::revision_forms::RevisionCacheForm<
            super::revision_forms::RevisionSurfaceParameterization<FiniteReal>,
        >,
    > {
        self.native
            .as_ref()
            .and_then(|construction| construction.cache.as_ref().and_then(CacheContract::form))
            .map(|form| &form.cache)
    }
    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: super::legacy_cache::ToleranceWrite,
    ) -> super::legacy_cache::RevisionCacheWrite {
        super::legacy_cache::write_revision_form_tolerance(
            self.native
                .as_mut()
                .and_then(|construction| {
                    construction
                        .cache
                        .as_mut()
                        .and_then(CacheContract::form_mut)
                })
                .map(|form| &mut form.cache),
            write,
        )
    }
}

impl DeformableSurfacePayload {
    pub(super) fn revision_cache(
        &self,
    ) -> Option<
        &super::revision_forms::RevisionCacheForm<
            super::revision_forms::RevisionSurfaceParameterization<FiniteReal>,
        >,
    > {
        self.construction
            .cache
            .as_ref()
            .and_then(CacheContract::form)
            .map(|form| &form.cache)
    }
    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: super::legacy_cache::ToleranceWrite,
    ) -> super::legacy_cache::RevisionCacheWrite {
        super::legacy_cache::write_revision_form_tolerance(
            self.construction
                .cache
                .as_mut()
                .and_then(CacheContract::form_mut)
                .map(|form| &mut form.cache),
            write,
        )
    }
}

impl BlendSurfacePayload {
    pub(super) fn revision_cache(
        &self,
    ) -> Option<
        &super::revision_forms::RevisionCacheForm<
            super::revision_forms::RevisionSurfaceParameterization<FiniteReal>,
        >,
    > {
        self.cache
            .as_ref()
            .and_then(CacheContract::form)
            .map(|construction| &construction.cache)
    }
    pub(super) fn write_revision_fit_tolerance(
        &mut self,
        write: super::legacy_cache::ToleranceWrite,
    ) -> super::legacy_cache::RevisionCacheWrite {
        super::legacy_cache::write_revision_form_tolerance(
            self.cache
                .as_mut()
                .and_then(CacheContract::form_mut)
                .map(|construction| &mut construction.cache),
            write,
        )
    }
}

impl VariableBlendSurfacePayload {
    /// Change the effective fit tolerance of the approximation cache.
    ///
    /// The narrow write route: the borrow of the cache stays inside this
    /// method, so the payload lends no admitted interior.
    pub(super) fn write_cache_fit_tolerance(
        &mut self,
        value: Option<super::legacy_cache::FitTolerance>,
    ) -> Result<(), super::legacy_cache::CacheContractError> {
        super::procedural_surfaces::set_variable_blend_cache(&mut self.construction.cache, value)
    }

    pub(super) fn scale_cache_fit_tolerance(
        &mut self,
        scale: crate::scalar::PositiveReal,
    ) -> Result<(), super::legacy_cache::CacheContractError> {
        self.construction.cache.scale_fit_tolerance(scale)
    }
}

impl BlendSurfacePayload {
    /// Set the resolved blend support sides.
    pub fn set_supports(&mut self, supports: [Option<BlendSupport>; 2]) {
        self.supports = supports;
    }
    /// Set the resolved spine curve.
    pub fn set_spine(&mut self, spine: Option<CurveId>) {
        self.spine = spine;
    }
    /// Set the radius law.
    pub fn set_radius(&mut self, radius: BlendRadiusLaw) {
        self.radius = radius;
    }
}

/// Whether an admitted pair is ordered.
fn ordered(range: &[FiniteReal; 2]) -> bool {
    range[0] <= range[1]
}

/// Whether an admitted optional pair is ordered when both ends are present.
fn optional_ordered(range: &[Option<FiniteReal>; 2]) -> bool {
    match range {
        [Some(lower), Some(upper)] => lower <= upper,
        [None | Some(_), None] | [None, Some(_)] => true,
    }
}

impl CompoundSurfacePayload {
    /// Solved-cache fit contract this construction states.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache
    }

    /// Mutable legacy solved-cache slot this construction states.
    pub(super) const fn legacy_cache_slot_mut(&mut self) -> LegacyCacheSlot<'_> {
        LegacyCacheSlot::Optional(&mut self.cache)
    }
}

impl CompoundLoftSurfacePayload {
    /// Solved-cache fit contract this construction states.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache
    }

    /// Mutable legacy solved-cache slot this construction states.
    pub(super) const fn legacy_cache_slot_mut(&mut self) -> LegacyCacheSlot<'_> {
        LegacyCacheSlot::Optional(&mut self.cache)
    }
}

impl ScaledCompoundLoftSurfacePayload {
    /// Solved-cache fit contract this construction states.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache
    }

    /// Mutable legacy solved-cache slot this construction states.
    pub(super) const fn legacy_cache_slot_mut(&mut self) -> LegacyCacheSlot<'_> {
        LegacyCacheSlot::Optional(&mut self.cache)
    }
}

impl SkinSurfacePayload {
    /// Solved-cache fit contract this construction states.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache
    }

    /// Mutable legacy solved-cache slot this construction states.
    pub(super) const fn legacy_cache_slot_mut(&mut self) -> LegacyCacheSlot<'_> {
        LegacyCacheSlot::Optional(&mut self.cache)
    }
}

impl LawSurfacePayload {
    /// Solved-cache fit contract the full tail states.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        match &self.construction.tail {
            crate::geometry::laws::LawSurfaceTail::Full { cache } => Some(*cache),
            _ => None,
        }
    }

    /// Mutable solved-cache slot of the full tail. Other tails carry no
    /// solved cache and state no slot. The full tail always states one, so
    /// the slot is required.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        match &mut self.construction.tail {
            crate::geometry::laws::LawSurfaceTail::Full { cache } => {
                Some(LegacyCacheSlot::Required(cache))
            }
            _ => None,
        }
    }
}

impl NetSurfacePayload {
    /// Solved-cache fit contract this construction states.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache
    }

    /// Mutable legacy solved-cache slot this construction states.
    pub(super) const fn legacy_cache_slot_mut(&mut self) -> LegacyCacheSlot<'_> {
        LegacyCacheSlot::Optional(&mut self.cache)
    }
}

impl G2BlendSurfacePayload {
    /// Solved-cache fit contract this construction states.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache
    }

    /// Mutable legacy solved-cache slot this construction states.
    pub(super) const fn legacy_cache_slot_mut(&mut self) -> LegacyCacheSlot<'_> {
        LegacyCacheSlot::Optional(&mut self.cache)
    }
}

impl SubsetSurfaceConstruction {
    /// Solved-cache fit contract this construction states.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache
    }

    /// Mutable legacy solved-cache slot this construction states.
    pub(super) const fn legacy_cache_slot_mut(&mut self) -> LegacyCacheSlot<'_> {
        LegacyCacheSlot::Optional(&mut self.cache)
    }
}

impl TaperSurfaceConstruction {
    /// Solved-cache fit contract this construction states, absent when a
    /// revision-gated form states it instead.
    #[must_use]
    pub fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache.as_ref().and_then(CacheContract::legacy_cache)
    }

    /// Mutable legacy solved-cache slot, absent when a revision-gated form
    /// states the tolerance instead.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        CacheContract::legacy_cache_home(&mut self.cache).map(LegacyCacheSlot::Optional)
    }
}

impl ExtrusionSurfaceConstruction {
    /// Solved-cache fit contract this construction states, absent when a
    /// revision-gated form states it instead.
    #[must_use]
    pub fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache.as_ref().and_then(CacheContract::legacy_cache)
    }

    /// Mutable legacy solved-cache slot, absent when a revision-gated form
    /// states the tolerance instead.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        CacheContract::legacy_cache_home(&mut self.cache).map(LegacyCacheSlot::Optional)
    }
}

impl RevolutionSurfaceConstruction {
    /// Solved-cache fit contract this construction states, absent when a
    /// revision-gated form states it instead.
    #[must_use]
    pub fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache.as_ref().and_then(CacheContract::legacy_cache)
    }

    /// Mutable legacy solved-cache slot, absent when a revision-gated form
    /// states the tolerance instead.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        CacheContract::legacy_cache_home(&mut self.cache).map(LegacyCacheSlot::Optional)
    }
}

impl SumSurfaceConstruction {
    /// Solved-cache fit contract this construction states, absent when a
    /// revision-gated form states it instead.
    #[must_use]
    pub fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache.as_ref().and_then(CacheContract::legacy_cache)
    }

    /// Mutable legacy solved-cache slot, absent when a revision-gated form
    /// states the tolerance instead.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        CacheContract::legacy_cache_home(&mut self.cache).map(LegacyCacheSlot::Optional)
    }
}

impl LoftSurfacePayload {
    /// Solved-cache fit contract the legacy ASM record states, absent when
    /// the record stated none or the layout is the revision form.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        match &self.layout {
            LoftLayout::Legacy { cache, .. } => *cache,
            LoftLayout::Revision { .. } => None,
        }
    }

    /// Mutable legacy solved-cache slot, absent when the layout is the
    /// revision form.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        match &mut self.layout {
            LoftLayout::Legacy { cache, .. } => Some(LegacyCacheSlot::Optional(cache)),
            LoftLayout::Revision { .. } => None,
        }
    }
}

impl ExactSurfacePayload {
    /// Solved-cache fit contract stated apart from a revision record: that of
    /// the legacy ASM record, or the construction's own where no ASM record was
    /// stated.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        match &self.asm {
            Some(ExactSpline::Legacy { cache, .. }) => *cache,
            Some(ExactSpline::Revision { .. }) => None,
            None => self.cache,
        }
    }

    /// Mutable slot of [`Self::legacy_cache`], absent when the revision record
    /// states the tolerance instead.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        match &mut self.asm {
            Some(ExactSpline::Legacy { cache, .. }) => Some(LegacyCacheSlot::Optional(cache)),
            Some(ExactSpline::Revision { .. }) => None,
            None => Some(LegacyCacheSlot::Optional(&mut self.cache)),
        }
    }
}

impl OffsetSurfaceConstruction {
    /// Solved-cache fit contract stated apart from a revision form.
    ///
    /// The construction cache is that contract when no ASM record was stated.
    /// A legacy ASM record carries its own cache. A document does not state
    /// both.
    #[must_use]
    pub const fn legacy_cache(&self) -> Option<LegacyCache> {
        if self.cache.is_some() {
            return self.cache;
        }
        match &self.asm {
            Some(OffsetAsm::Legacy { cache, .. }) => *cache,
            _ => None,
        }
    }

    /// Mutable legacy solved-cache slot.
    ///
    /// A neutral offset writes the construction cache. A legacy ASM record
    /// writes the cache it carries. A revision form states none.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        match &mut self.asm {
            Some(OffsetAsm::Legacy { cache, .. }) => Some(LegacyCacheSlot::Optional(cache)),
            Some(_) => None,
            None => Some(LegacyCacheSlot::Optional(&mut self.cache)),
        }
    }
}

impl DeformableSurfacePayload {
    /// Solved-cache fit contract this construction states.
    #[must_use]
    pub fn legacy_cache(&self) -> Option<LegacyCache> {
        self.construction
            .cache
            .as_ref()
            .and_then(CacheContract::legacy_cache)
    }

    /// Mutable legacy solved-cache slot, absent when a revision-gated form
    /// states the tolerance instead.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        CacheContract::legacy_cache_home(&mut self.construction.cache)
            .map(LegacyCacheSlot::Optional)
    }
}

impl SweepSurfacePayload {
    /// Solved-cache fit contract the native construction states.
    #[must_use]
    pub fn legacy_cache(&self) -> Option<LegacyCache> {
        self.native
            .as_ref()
            .and_then(|construction| construction.cache.as_ref())
            .and_then(CacheContract::legacy_cache)
    }

    /// Mutable legacy solved-cache slot of the native construction. A sweep
    /// with no native construction, or one whose cache is revision-gated,
    /// states no slot.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        self.native
            .as_mut()
            .and_then(|construction| CacheContract::legacy_cache_home(&mut construction.cache))
            .map(LegacyCacheSlot::Optional)
    }
}

impl BlendSurfacePayload {
    /// Solved-cache fit contract this construction states.
    #[must_use]
    pub fn legacy_cache(&self) -> Option<LegacyCache> {
        self.cache.as_ref().and_then(CacheContract::legacy_cache)
    }

    /// Mutable legacy solved-cache slot, absent when a revision-gated form
    /// states the tolerance instead.
    pub(super) fn legacy_cache_slot_mut(&mut self) -> Option<LegacyCacheSlot<'_>> {
        CacheContract::legacy_cache_home(&mut self.cache).map(LegacyCacheSlot::Optional)
    }
}

#[cfg(test)]
mod tests;

// Each optional key below names itself in whatever it refuses.
cadmpeg_core::named_optional_field!(deserialize_pcurve, PcurveGeometry, "pcurve");
cadmpeg_core::named_optional_field!(
    deserialize_parameter_interval,
    [f64; 2],
    "parameter_interval"
);
cadmpeg_core::named_optional_field!(deserialize_native_position, Point3, "native_position");
cadmpeg_core::named_optional_field!(
    deserialize_angular_parameter_interval,
    [f64; 2],
    "angular_parameter_interval"
);
cadmpeg_core::named_optional_field!(
    deserialize_linear_support_extension,
    bool,
    "linear_support_extension"
);
cadmpeg_core::named_optional_field!(deserialize_offset_asm, OffsetAsm, "asm");
cadmpeg_core::named_optional_field!(deserialize_exact_asm, ExactSpline, "asm");
cadmpeg_core::named_optional_field!(deserialize_closure_interval<R>, [Option<R>; 2], "interval");
cadmpeg_core::named_optional_field!(
    deserialize_parameter_ranges,
    [[f64; 2]; 2],
    "parameter_ranges"
);
cadmpeg_core::named_optional_field!(
    deserialize_subset_surface_construction_u_sense,
    bool,
    "u_sense"
);
cadmpeg_core::named_optional_field!(
    deserialize_subset_surface_construction_v_sense,
    bool,
    "v_sense"
);
cadmpeg_core::named_optional_field!(deserialize_cache, LegacyCache, "cache");
cadmpeg_core::named_optional_field!(deserialize_native, Box<SweepSurfaceConstruction>, "native");
cadmpeg_core::named_optional_field!(deserialize_spine, CurveId, "spine");

mod identity_rewrite;

cadmpeg_core::named_optional_field!(deserialize_self_intersect, bool, "self_intersect");
cadmpeg_core::named_optional_field!(deserialize_contract<F>, CacheContract<F>, "cache");
