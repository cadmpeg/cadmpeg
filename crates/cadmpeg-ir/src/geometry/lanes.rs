// SPDX-License-Identifier: Apache-2.0
//! Admission and raw views of the construction records a procedural store
//! holds.
//!
//! A source states each record raw: `f64` scalars, `Vector3` vectors and
//! `Point3` points. A store admits the record once, into the instantiation
//! whose scalars are `FiniteReal`, whose vectors are `FiniteVector3` and whose
//! points are `FinitePoint3`, and holds that instantiation. `admit` is the one
//! walk over a raw record; it is absent when a stored value is not finite.
//! `to_raw` hands the raw values back to a reader that writes or edits them.

use super::blends::{G2BlendFullSupport, RollingBallJetSite, RollingBallSideExtension};
use super::curve_offsets::{CurveOffsetCoordinate, CurveOffsetLawBasis};
use super::laws::{LawExpression, LAW_EXPRESSION_DEPTH_LIMIT};
use super::legacy_cache::{CacheContract, FitTolerance, LegacyCache};
use super::lofts::CompoundLoftScales;
use super::pcurve::PcurveGeometry;
use super::procedural_curves::DeformableCurveSource;
use super::revision_forms::RevisionCacheForm;
use super::surface_curves::{ProjectionRole, SpringLayout};
use super::variable_blends::{
    EdgeOffsetDiscriminator, VariableBlendBareCrossSection, VariableBlendConvexity,
    VariableBlendInterpolationPoint, VariableBlendRenderMode, VariableBlendSupportKind,
    VariableBlendSurfaceSubtype, VariableBlendTerminal, VariableBlendValue,
    VariableBlendValuePayload,
};
use super::LegacyExtensionFlags;
use crate::ids::{CurveId, SurfaceId};
use crate::math::{Point3, Vector3};
use crate::scalar::{FiniteReal, PositiveI64};
use crate::topology::{IncreasingParameterInterval, ParameterInterval};
use crate::units::{FinitePoint3, FiniteVector3};
use std::num::NonZeroI64;

/// A value whose raw representation admits into a finite representation and
/// converts back to raw.
pub(crate) trait LaneValue: Sized {
    type Admitted;

    fn admit_lane(self) -> Option<Self::Admitted>;
    fn to_raw_lane(admitted: &Self::Admitted) -> Self;
}

impl LaneValue for f64 {
    type Admitted = FiniteReal;

    fn admit_lane(self) -> Option<Self::Admitted> {
        FiniteReal::new(self)
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        admitted.get()
    }
}

impl LaneValue for Vector3 {
    type Admitted = FiniteVector3;

    fn admit_lane(self) -> Option<Self::Admitted> {
        FiniteVector3::new(self)
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        admitted.get()
    }
}

impl LaneValue for Point3 {
    type Admitted = FinitePoint3;

    fn admit_lane(self) -> Option<Self::Admitted> {
        FinitePoint3::new(self)
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        admitted.get()
    }
}

macro_rules! pass_through {
    ($($ty:ty),* $(,)?) => {
        $(
            impl LaneValue for $ty {
                type Admitted = Self;

                fn admit_lane(self) -> Option<Self> {
                    Some(self)
                }

                fn to_raw_lane(admitted: &Self) -> Self {
                    admitted.clone()
                }
            }
        )*
    };
}

pass_through!(
    bool,
    i64,
    u32,
    usize,
    String,
    PositiveI64,
    NonZeroI64,
    FitTolerance,
    LegacyCache,
    ParameterInterval,
    IncreasingParameterInterval,
    CurveId,
    SurfaceId,
    PcurveGeometry,
    LegacyExtensionFlags,
    G2BlendFullSupport,
    RollingBallSideExtension,
    ProjectionRole,
    DeformableCurveSource,
    CurveOffsetCoordinate,
    CurveOffsetLawBasis,
    EdgeOffsetDiscriminator,
    VariableBlendBareCrossSection,
    VariableBlendConvexity,
    VariableBlendRenderMode,
    VariableBlendSupportKind,
    VariableBlendSurfaceSubtype,
    cadmpeg_core::text::NonBlankString,
);

impl<T: LaneValue> LaneValue for Option<T> {
    type Admitted = Option<T::Admitted>;

    fn admit_lane(self) -> Option<Self::Admitted> {
        match self {
            Some(value) => Some(Some(value.admit_lane()?)),
            None => Some(None),
        }
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        admitted.as_ref().map(LaneValue::to_raw_lane)
    }
}

impl<T: LaneValue> LaneValue for Box<T> {
    type Admitted = Box<T::Admitted>;

    fn admit_lane(self) -> Option<Self::Admitted> {
        Some(Box::new((*self).admit_lane()?))
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        Box::new(T::to_raw_lane(admitted))
    }
}

impl<T: LaneValue> LaneValue for Vec<T> {
    type Admitted = Vec<T::Admitted>;

    fn admit_lane(self) -> Option<Self::Admitted> {
        self.into_iter().map(LaneValue::admit_lane).collect()
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        admitted.iter().map(LaneValue::to_raw_lane).collect()
    }
}

impl<T: LaneValue, const N: usize> LaneValue for [T; N] {
    type Admitted = [T::Admitted; N];

    fn admit_lane(self) -> Option<Self::Admitted> {
        let mut admitted = Vec::with_capacity(N);
        for item in self {
            admitted.push(item.admit_lane()?);
        }
        admitted.try_into().ok()
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        std::array::from_fn(|index| T::to_raw_lane(&admitted[index]))
    }
}

impl<A: LaneValue, B: LaneValue> LaneValue for (A, B) {
    type Admitted = (A::Admitted, B::Admitted);

    fn admit_lane(self) -> Option<Self::Admitted> {
        Some((self.0.admit_lane()?, self.1.admit_lane()?))
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        (A::to_raw_lane(&admitted.0), B::to_raw_lane(&admitted.1))
    }
}

impl<P: LaneValue> LaneValue for RevisionCacheForm<P> {
    type Admitted = RevisionCacheForm<P::Admitted>;

    fn admit_lane(self) -> Option<Self::Admitted> {
        Some(match self {
            Self::SolvedCache { fit_tolerance } => RevisionCacheForm::SolvedCache { fit_tolerance },
            Self::Parameterization(parameterization) => {
                RevisionCacheForm::Parameterization(parameterization.admit_lane()?)
            }
        })
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        match admitted {
            RevisionCacheForm::SolvedCache { fit_tolerance } => RevisionCacheForm::SolvedCache {
                fit_tolerance: *fit_tolerance,
            },
            RevisionCacheForm::Parameterization(parameterization) => {
                RevisionCacheForm::Parameterization(P::to_raw_lane(parameterization))
            }
        }
    }
}

impl RevisionCacheForm {
    pub(super) fn admit(
        self,
    ) -> Option<RevisionCacheForm<super::revision_forms::RevisionSurfaceParameterization<FiniteReal>>>
    {
        self.admit_lane()
    }
}

impl RevisionCacheForm<super::surface_curves::CacheFirstCurveParameterization> {
    pub(super) fn admit(
        self,
    ) -> Option<RevisionCacheForm<super::surface_curves::CacheFirstCurveParameterization<FiniteReal>>>
    {
        self.admit_lane()
    }
}

impl RevisionCacheForm<super::revision_forms::RevisionSurfaceParameterization<FiniteReal>> {
    /// The form with a raw parameterization.
    #[must_use]
    pub fn to_raw(&self) -> RevisionCacheForm {
        <RevisionCacheForm as LaneValue>::to_raw_lane(self)
    }
}

impl RevisionCacheForm<super::surface_curves::CacheFirstCurveParameterization<FiniteReal>> {
    /// The form with a raw parameterization.
    #[must_use]
    pub fn to_raw(
        &self,
    ) -> RevisionCacheForm<super::surface_curves::CacheFirstCurveParameterization> {
        <RevisionCacheForm<super::surface_curves::CacheFirstCurveParameterization> as LaneValue>::to_raw_lane(self)
    }
}

impl<F> CacheContract<F> {
    pub(super) fn admit_form<G>(
        self,
        admit: impl FnOnce(F) -> Option<G>,
    ) -> Option<CacheContract<G>> {
        Some(match self {
            Self::Legacy { cache } => CacheContract::Legacy { cache },
            Self::Revision { form } => CacheContract::Revision { form: admit(form)? },
        })
    }

    pub(crate) fn view_form<G>(&self, view: impl FnOnce(&F) -> G) -> CacheContract<G> {
        match self {
            Self::Legacy { cache } => CacheContract::Legacy { cache: *cache },
            Self::Revision { form } => CacheContract::Revision { form: view(form) },
        }
    }
}

impl<F: LaneValue> LaneValue for CacheContract<F> {
    type Admitted = CacheContract<F::Admitted>;

    fn admit_lane(self) -> Option<Self::Admitted> {
        self.admit_form(LaneValue::admit_lane)
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        admitted.view_form(LaneValue::to_raw_lane)
    }
}

impl<const CAPACITY: usize> LaneValue for CompoundLoftScales<CAPACITY> {
    type Admitted = CompoundLoftScales<CAPACITY, FiniteReal, FiniteVector3>;

    fn admit_lane(self) -> Option<Self::Admitted> {
        Some(CompoundLoftScales(self.0.admit_lane()?))
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        CompoundLoftScales(LaneValue::to_raw_lane(&admitted.0))
    }
}

impl<const CAPACITY: usize> CompoundLoftScales<CAPACITY, FiniteReal, FiniteVector3> {
    /// The scales with raw members.
    #[must_use]
    pub fn to_raw(&self) -> CompoundLoftScales<CAPACITY> {
        LaneValue::to_raw_lane(self)
    }
}

impl RollingBallJetSite {
    pub(super) fn admit(
        self,
    ) -> Result<RollingBallJetSite<FiniteReal, FiniteVector3, FinitePoint3>, &'static str> {
        const VALUES: &str = "rolling-ball jet site coordinates and angle must be finite";
        const DERIVATIVES: &str = "rolling-ball jet site derivatives must be finite";
        let [first_limit, second_limit, center] =
            FinitePoint3::array([self.first_limit, self.second_limit, self.center])
                .ok_or(VALUES)?;
        let angle = FiniteReal::new(self.angle).ok_or(VALUES)?;
        Ok(RollingBallJetSite {
            first_limit,
            second_limit,
            center,
            angle,
            first_derivative: self.first_derivative.admit().ok_or(DERIVATIVES)?,
            second_derivative: self.second_derivative.admit().ok_or(DERIVATIVES)?,
        })
    }
}

impl LaneValue for RollingBallJetSite {
    type Admitted = RollingBallJetSite<FiniteReal, FiniteVector3, FinitePoint3>;

    fn admit_lane(self) -> Option<Self::Admitted> {
        self.admit().ok()
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        RollingBallJetSite {
            first_limit: admitted.first_limit.get(),
            second_limit: admitted.second_limit.get(),
            center: admitted.center.get(),
            angle: admitted.angle.get(),
            first_derivative: admitted.first_derivative.to_raw(),
            second_derivative: admitted.second_derivative.to_raw(),
        }
    }
}

impl RollingBallJetSite<FiniteReal, FiniteVector3, FinitePoint3> {
    /// The site with raw points, angle and derivatives.
    #[must_use]
    pub fn to_raw(&self) -> RollingBallJetSite {
        LaneValue::to_raw_lane(self)
    }
}

impl VariableBlendValue {
    fn admit_at_depth(
        self,
        depth: usize,
    ) -> Option<VariableBlendValue<FiniteReal, FiniteVector3, FinitePoint3>> {
        if depth > LAW_EXPRESSION_DEPTH_LIMIT {
            return None;
        }
        Some(VariableBlendValue {
            modern_flag: self.modern_flag,
            calibrated: self.calibrated,
            payload: self.payload.admit_at_depth(depth)?,
        })
    }

    pub(crate) fn admit(
        self,
    ) -> Option<VariableBlendValue<FiniteReal, FiniteVector3, FinitePoint3>> {
        self.admit_at_depth(0)
    }
}

impl LaneValue for VariableBlendValue {
    type Admitted = VariableBlendValue<FiniteReal, FiniteVector3, FinitePoint3>;

    fn admit_lane(self) -> Option<Self::Admitted> {
        self.admit()
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        VariableBlendValue {
            modern_flag: admitted.modern_flag,
            calibrated: admitted.calibrated,
            payload: admitted.payload.to_raw(),
        }
    }
}

impl VariableBlendValue<FiniteReal, FiniteVector3, FinitePoint3> {
    /// The value with a raw payload, iteratively.
    #[must_use]
    pub fn to_raw(&self) -> VariableBlendValue {
        LaneValue::to_raw_lane(self)
    }
}

impl VariableBlendValuePayload {
    fn admit_at_depth(
        self,
        depth: usize,
    ) -> Option<VariableBlendValuePayload<FiniteReal, FiniteVector3, FinitePoint3>> {
        if depth > LAW_EXPRESSION_DEPTH_LIMIT {
            return None;
        }
        Some(match self {
            Self::TwoEnds {
                discriminator,
                parameters,
                radii,
            } => VariableBlendValuePayload::TwoEnds {
                discriminator,
                parameters: parameters.admit_lane()?,
                radii: radii.admit_lane()?,
            },
            Self::FixedWidth {
                discriminator,
                parameters,
                width,
            } => VariableBlendValuePayload::FixedWidth {
                discriminator,
                parameters: parameters.admit_lane()?,
                width: width.admit_lane()?,
            },
            Self::EdgeOffset {
                discriminator,
                scalars,
                lengths,
            } => VariableBlendValuePayload::EdgeOffset {
                discriminator,
                scalars: scalars.admit_lane()?,
                lengths: lengths.admit_lane()?,
            },
            Self::Functional {
                discriminator,
                parameter,
                radius,
                function,
                terminal,
            } => VariableBlendValuePayload::Functional {
                discriminator,
                parameter: parameter.admit_lane()?,
                radius: radius.admit_lane()?,
                function,
                terminal: terminal.admit_lane()?,
            },
            Self::Constant {
                discriminator,
                parameters,
                radius,
                variable_chamfer,
                chamfer_type,
                nested,
            } => VariableBlendValuePayload::Constant {
                discriminator,
                parameters: parameters.admit_lane()?,
                radius: radius.admit_lane()?,
                variable_chamfer,
                chamfer_type,
                nested: Box::new(nested.admit_at_depth(depth + 1)?),
            },
            Self::Interpolated {
                discriminator,
                parameter,
                radius,
                function,
                enum_count,
                enum_tagged,
                points,
            } => VariableBlendValuePayload::Interpolated {
                discriminator,
                parameter: parameter.admit_lane()?,
                radius: radius.admit_lane()?,
                function,
                enum_count,
                enum_tagged,
                points: points.admit_lane()?,
            },
        })
    }
}

impl VariableBlendValuePayload<FiniteReal, FiniteVector3, FinitePoint3> {
    /// The payload with raw scalars and controls, iteratively.
    #[must_use]
    pub fn to_raw(&self) -> VariableBlendValuePayload {
        let mut frames = Vec::new();
        let mut current = self;
        let mut raw = loop {
            match current {
                Self::Constant {
                    discriminator,
                    parameters,
                    radius,
                    variable_chamfer,
                    chamfer_type,
                    nested,
                } => {
                    frames.push((
                        nested.modern_flag,
                        nested.calibrated,
                        *discriminator,
                        FiniteReal::raw_array(*parameters),
                        radius.get(),
                        *variable_chamfer,
                        *chamfer_type,
                    ));
                    current = &nested.payload;
                }
                Self::TwoEnds {
                    discriminator,
                    parameters,
                    radii,
                } => {
                    break VariableBlendValuePayload::TwoEnds {
                        discriminator: *discriminator,
                        parameters: LaneValue::to_raw_lane(parameters),
                        radii: LaneValue::to_raw_lane(radii),
                    };
                }
                Self::FixedWidth {
                    discriminator,
                    parameters,
                    width,
                } => {
                    break VariableBlendValuePayload::FixedWidth {
                        discriminator: *discriminator,
                        parameters: LaneValue::to_raw_lane(parameters),
                        width: width.get(),
                    };
                }
                Self::EdgeOffset {
                    discriminator,
                    scalars,
                    lengths,
                } => {
                    break VariableBlendValuePayload::EdgeOffset {
                        discriminator: *discriminator,
                        scalars: LaneValue::to_raw_lane(scalars),
                        lengths: LaneValue::to_raw_lane(lengths),
                    };
                }
                Self::Functional {
                    discriminator,
                    parameter,
                    radius,
                    function,
                    terminal,
                } => {
                    break VariableBlendValuePayload::Functional {
                        discriminator: *discriminator,
                        parameter: parameter.get(),
                        radius: radius.get(),
                        function: function.clone(),
                        terminal: terminal.as_ref().map(VariableBlendTerminal::to_raw),
                    };
                }
                Self::Interpolated {
                    discriminator,
                    parameter,
                    radius,
                    function,
                    enum_count,
                    enum_tagged,
                    points,
                } => {
                    break VariableBlendValuePayload::Interpolated {
                        discriminator: *discriminator,
                        parameter: parameter.get(),
                        radius: radius.get(),
                        function: function.clone(),
                        enum_count: *enum_count,
                        enum_tagged: *enum_tagged,
                        points: points
                            .iter()
                            .map(VariableBlendInterpolationPoint::to_raw)
                            .collect(),
                    };
                }
            }
        };
        while let Some((
            modern_flag,
            calibrated,
            discriminator,
            parameters,
            radius,
            variable_chamfer,
            chamfer_type,
        )) = frames.pop()
        {
            raw = VariableBlendValuePayload::Constant {
                discriminator,
                parameters,
                radius,
                variable_chamfer,
                chamfer_type,
                nested: Box::new(VariableBlendValue {
                    modern_flag,
                    calibrated,
                    payload: raw,
                }),
            };
        }
        raw
    }
}

impl LawExpression {
    fn admit_at_depth(
        self,
        depth: usize,
    ) -> Option<LawExpression<FiniteReal, FiniteVector3, FinitePoint3>> {
        if depth > LAW_EXPRESSION_DEPTH_LIMIT {
            return None;
        }
        Some(match self {
            Self::Null {} => LawExpression::Null {},
            Self::Text { value } => LawExpression::Text { value },
            Self::Integer { value } => LawExpression::Integer { value },
            Self::Double { value } => LawExpression::Double {
                value: value.admit_lane()?,
            },
            Self::Point { value } => LawExpression::Point {
                value: value.admit_lane()?,
            },
            Self::Vector { value } => LawExpression::Vector {
                value: value.admit_lane()?,
            },
            Self::Transform { scalars, enums } => LawExpression::Transform {
                scalars: scalars.admit_lane()?,
                enums,
            },
            Self::TransformVec {
                vectors,
                scale,
                flags,
            } => LawExpression::TransformVec {
                vectors: vectors.admit_lane()?,
                scale: scale.admit_lane()?,
                flags,
            },
            Self::Edge { curve, parameters } => LawExpression::Edge {
                curve: curve.admit()?,
                parameters: parameters.admit_lane()?,
            },
            Self::Spline {
                native_id,
                knots,
                controls,
                point,
            } => LawExpression::Spline {
                native_id,
                knots: knots.admit_lane()?,
                controls: controls.admit_lane()?,
                point: point.admit_lane()?,
            },
            Self::Algebraic { operator, operands } => LawExpression::Algebraic {
                operator,
                operands: operands
                    .into_iter()
                    .map(|operand| operand.admit_at_depth(depth + 1))
                    .collect::<Option<Vec<_>>>()?,
            },
        })
    }

    pub(crate) fn admit(self) -> Option<LawExpression<FiniteReal, FiniteVector3, FinitePoint3>> {
        self.admit_at_depth(0)
    }
}

impl LaneValue for LawExpression {
    type Admitted = LawExpression<FiniteReal, FiniteVector3, FinitePoint3>;

    fn admit_lane(self) -> Option<Self::Admitted> {
        self.admit()
    }

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {
        match admitted {
            LawExpression::Null {} => LawExpression::Null {},
            LawExpression::Text { value } => LawExpression::Text {
                value: value.clone(),
            },
            LawExpression::Integer { value } => LawExpression::Integer { value: *value },
            LawExpression::Double { value } => LawExpression::Double { value: value.get() },
            LawExpression::Point { value } => LawExpression::Point { value: value.get() },
            LawExpression::Vector { value } => LawExpression::Vector { value: value.get() },
            LawExpression::Transform { scalars, enums } => LawExpression::Transform {
                scalars: LaneValue::to_raw_lane(scalars),
                enums: *enums,
            },
            LawExpression::TransformVec {
                vectors,
                scale,
                flags,
            } => LawExpression::TransformVec {
                vectors: LaneValue::to_raw_lane(vectors),
                scale: scale.get(),
                flags: *flags,
            },
            LawExpression::Edge { curve, parameters } => LawExpression::Edge {
                curve: curve.to_raw(),
                parameters: LaneValue::to_raw_lane(parameters),
            },
            LawExpression::Spline {
                native_id,
                knots,
                controls,
                point,
            } => LawExpression::Spline {
                native_id: *native_id,
                knots: LaneValue::to_raw_lane(knots),
                controls: LaneValue::to_raw_lane(controls),
                point: point.get(),
            },
            LawExpression::Algebraic { operator, operands } => LawExpression::Algebraic {
                operator: operator.clone(),
                operands: operands.iter().map(LawExpression::to_raw).collect(),
            },
        }
    }
}

impl LawExpression<FiniteReal, FiniteVector3, FinitePoint3> {
    /// The expression with raw scalars, points and vectors.
    #[must_use]
    pub fn to_raw(&self) -> LawExpression {
        LaneValue::to_raw_lane(self)
    }
}

impl SpringLayout {
    pub(super) fn admit(self) -> Option<SpringLayout<FiniteReal, ParameterInterval>> {
        Some(match self {
            Self::ContextFirst {
                supports,
                first_pcurve,
                second_pcurve,
                parameter_range,
                discontinuities,
                discontinuity_flag,
                cache,
            } => SpringLayout::ContextFirst {
                supports: supports.admit_lane()?,
                first_pcurve: first_pcurve.admit_lane()?,
                second_pcurve,
                parameter_range: ParameterInterval::new(parameter_range).ok()?,
                discontinuities: discontinuities.admit_lane()?,
                discontinuity_flag,
                cache,
            },
            Self::CacheFirst { context, form } => SpringLayout::CacheFirst {
                context,
                form: form.admit()?,
            },
        })
    }
}

impl SpringLayout<FiniteReal, ParameterInterval> {
    /// The layout with raw replacement ranges, interval and discontinuities,
    /// or raw cache-first form.
    #[must_use]
    pub fn to_raw(&self) -> SpringLayout {
        match self {
            Self::ContextFirst {
                supports,
                first_pcurve,
                second_pcurve,
                parameter_range,
                discontinuities,
                discontinuity_flag,
                cache,
            } => SpringLayout::ContextFirst {
                supports: LaneValue::to_raw_lane(supports),
                first_pcurve: LaneValue::to_raw_lane(first_pcurve),
                second_pcurve: second_pcurve.clone(),
                parameter_range: parameter_range.endpoints(),
                discontinuities: LaneValue::to_raw_lane(discontinuities),
                discontinuity_flag: *discontinuity_flag,
                cache: *cache,
            },
            Self::CacheFirst { context, form } => SpringLayout::CacheFirst {
                context: context.clone(),
                form: form.to_raw(),
            },
        }
    }
}
