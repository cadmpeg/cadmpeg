// SPDX-License-Identifier: Apache-2.0
//! Checked physical chart layouts and paired samples for solved charts.

use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{FiniteReal, Magnification, NonNegativeReal, NonZeroReal, PositiveReal};

/// At least two finite, spatially distinct chart points with native parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSamples {
    samples: cadmpeg_core::nonempty::NonEmpty<(FinitePoint3, FiniteReal)>,
}

impl ChartSamples {
    /// The samples of a chart that states only its points, in millimetres: the
    /// chord lengths between them accumulate the parameters. `None` where a
    /// coordinate or a parameter is not finite, or no two points differ.
    #[must_use]
    pub fn along_chords(points: Vec<Point3>, preamble: ChartPreamble) -> Option<Self> {
        let points = points
            .into_iter()
            .map(FinitePoint3::new)
            .collect::<Option<Vec<_>>>()?;
        Self::from_xyz3(points, preamble)
    }

    fn from_xyz3(points: Vec<FinitePoint3>, preamble: ChartPreamble) -> Option<Self> {
        if points.len() < 2 {
            return None;
        }

        if !points.windows(2).any(|pair| pair[0] != pair[1]) {
            return None;
        }

        let mut samples = Vec::new();
        let mut parameter = preamble.base_parameter();
        let mut previous = None::<FinitePoint3>;
        for point in points {
            if let Some(before) = previous {
                let chord_m = before.get().distance(point.get()) / 1000.0;
                parameter += chord_m * preamble.base_scale();
            }
            samples.push((point, FiniteReal::new(parameter)?));
            previous = Some(point);
        }
        cadmpeg_core::nonempty::NonEmpty::from_admitted_vec(samples).map(|samples| Self { samples })
    }
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn new(
        points: Vec<FinitePoint3>,
        parameters: Vec<FiniteReal>,
    ) -> Result<Self, &'static str> {
        if points.len() != parameters.len() {
            return Err("native_parameters: one value per point required");
        }
        if !points.windows(2).any(|pair| pair[0] != pair[1]) {
            return Err("points: distinct chart points required");
        }
        let samples = cadmpeg_core::nonempty::NonEmpty::new(points.into_iter().zip(parameters))
            .filter(|samples| samples.len() >= 2)
            .ok_or("points: at least two points required")?;
        Ok(Self { samples })
    }

    /// Construct the samples from plain coordinates and native parameters.
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_test_values(
        points: Vec<Point3>,
        parameters: Vec<f64>,
    ) -> Result<Self, &'static str> {
        let points = points
            .into_iter()
            .map(|point| FinitePoint3::new(point).ok_or("points: coordinates must be finite"))
            .collect::<Result<Vec<_>, _>>()?;
        Self::new(
            points,
            parameters
                .into_iter()
                .map(|value| FiniteReal::new(value).ok_or("native_parameters: must be finite"))
                .collect::<Result<Vec<_>, _>>()?,
        )
    }

    pub(super) fn from_pairs(pairs: Vec<(FinitePoint3, FiniteReal)>) -> Option<Self> {
        cadmpeg_core::nonempty::NonEmpty::from_admitted_vec(pairs)
            .filter(|samples| samples.len() >= 2)
            .map(|samples| Self { samples })
    }

    /// Every model-space chart point in sample order.
    #[must_use]
    pub fn points(&self) -> Vec<Point3> {
        self.samples.iter().map(|sample| sample.0.get()).collect()
    }
    pub(super) fn iter_points(&self) -> impl DoubleEndedIterator<Item = Point3> + '_ {
        self.samples.iter().map(|sample| sample.0.get())
    }
    pub(super) fn iter_finite_points(&self) -> impl Iterator<Item = FinitePoint3> + '_ {
        self.samples.iter().map(|sample| sample.0)
    }
    pub(crate) fn len(&self) -> usize {
        self.samples.len()
    }
    /// Every native chart parameter in sample order.
    #[must_use]
    pub fn parameters(&self) -> Vec<f64> {
        self.samples.iter().map(|sample| sample.1.get()).collect()
    }

    /// The first and the last model-space chart point.
    #[must_use]
    pub fn endpoints(&self) -> [Point3; 2] {
        [self.samples.first().0.get(), self.samples.last().0.get()]
    }

    pub(crate) fn parameter_range(&self) -> [f64; 2] {
        [self.samples.first().1.get(), self.samples.last().1.get()]
    }

    /// The samples with the terminator `(limit, branch)` as the chart end
    /// `end`, and whether the chart was extended to it. A limit within
    /// `tolerance` of the stored end replaces it. Another limit extends the
    /// chart where its branch point is that end. `None` for a terminator that
    /// does not match the end.
    #[must_use]
    pub fn terminated(
        &self,
        end: usize,
        (limit, branch): (Point3, Option<Point3>),
        tolerance: f64,
        chord_scale: Option<f64>,
    ) -> Option<(Self, bool)> {
        let stored = self.endpoints()[end];
        if limit.distance(stored) <= tolerance {
            return Some((self.with_endpoint(end, limit, chord_scale)?, false));
        }
        branch.filter(|branch| branch.distance(stored) <= tolerance)?;
        Some((self.extended_to(end, limit, chord_scale?)?, true))
    }

    pub(super) fn extended_to(&self, end: usize, point: Point3, base_scale: f64) -> Option<Self> {
        let point = FinitePoint3::new(point)?;
        let mut samples: Vec<_> = self.samples.iter().copied().collect();
        let (terminal, direction) = if end == 0 {
            (*self.samples.first(), -1.0)
        } else {
            (*self.samples.last(), 1.0)
        };
        (terminal.0 != point).then_some(())?;
        let chord_m = terminal.0.get().distance(point.get()) / 1000.0;
        let parameter = FiniteReal::new(terminal.1.get() + direction * chord_m * base_scale)?;
        if end == 0 {
            samples.insert(0, (point, parameter));
        } else {
            samples.push((point, parameter));
        }
        cadmpeg_core::nonempty::NonEmpty::from_admitted_vec(samples).map(|samples| Self { samples })
    }

    /// On a chart whose parameter runs along its chords at `chord_scale`, the
    /// parameter moves with a point past the end.
    fn with_endpoint(&self, end: usize, point: Point3, chord_scale: Option<f64>) -> Option<Self> {
        let point = FinitePoint3::new(point)?;
        let mut samples: Vec<_> = self.samples.iter().copied().collect();
        let beside = if end == 0 {
            samples.get(1).copied()
        } else {
            samples.iter().rev().nth(1).copied()
        };
        let (terminal, direction) = if end == 0 {
            (samples.first_mut()?, -1.0)
        } else {
            (samples.last_mut()?, 1.0)
        };
        if let (Some(scale), Some((beside, _))) = (chord_scale, beside) {
            let past = distance_past(beside.get(), terminal.0.get(), point.get());
            terminal.1 = FiniteReal::new(terminal.1.get() + direction * past * scale)?;
        }
        terminal.0 = point;
        cadmpeg_core::nonempty::NonEmpty::from_admitted_vec(samples).map(|samples| Self { samples })
    }

    pub(crate) fn with_parameters(&self, parameters: &[f64]) -> Option<Self> {
        if self.samples.len() != parameters.len() {
            return None;
        }
        let samples = self
            .samples
            .iter()
            .zip(parameters)
            .map(|(sample, parameter)| Some((sample.0, FiniteReal::new(*parameter)?)))
            .collect::<Option<Vec<_>>>()?;
        cadmpeg_core::nonempty::NonEmpty::from_admitted_vec(samples).map(|samples| Self { samples })
    }

    pub(super) fn replace_parameters_from(&mut self, other: &Self) -> bool {
        if self.samples.len() != other.samples.len() || self.samples.len() < 2 {
            return false;
        }

        let mut replacement = Vec::new();
        for (old, new) in self.samples.iter().zip(other.samples.iter()) {
            replacement.push((old.0, new.1));
        }
        let Some(samples) = cadmpeg_core::nonempty::NonEmpty::from_admitted_vec(replacement) else {
            return false;
        };
        self.samples = samples;
        true
    }
}

/// How far, in metres, `limit` lies past the chart end `end`, whose chord comes
/// from `beside`. Zero for a limit that does not lie past the end.
pub(super) fn distance_past(beside: Point3, end: Point3, limit: Point3) -> f64 {
    let step = limit.vector_from(end);
    if step.dot(end.vector_from(beside)) > 0.0 {
        step.norm() / 1000.0
    } else {
        0.0
    }
}

/// Serialized value used by both missing-parameter error slots.
pub const MISSING_PARAMETER: f64 = -31_415_800_000_000.0;

/// Checked finite chart preamble with a nonzero scale and a non-negative or
/// null chordal error.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartPreamble {
    base_parameter: FiniteReal,
    base_scale: NonZeroReal,
    base_scale_assumed: bool,
    chordal_error: Option<NonNegativeReal>,
    angular_error: FiniteReal,
}

/// A stated chordal error whose millimetre value overflows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FitToleranceOverflow;
impl ChartPreamble {
    /// Admit the serialized chart preamble fields.
    pub fn new(
        base_parameter: f64,
        base_scale: f64,
        chordal_error: f64,
        angular_error: f64,
    ) -> Result<Self, &'static str> {
        Self::build(
            base_parameter,
            base_scale,
            chordal_error,
            angular_error,
            false,
        )
    }

    /// Admit a chart preamble where a null `base_scale` sentinel defaults to
    /// unit metre chord speed (`1.0`) and sets [`Self::base_scale_assumed`].
    pub(crate) fn new_allowing_null_base_scale(
        base_parameter: f64,
        base_scale: f64,
        chordal_error: f64,
        angular_error: f64,
    ) -> Result<Self, &'static str> {
        Self::build(
            base_parameter,
            base_scale,
            chordal_error,
            angular_error,
            true,
        )
    }

    fn build(
        base_parameter: f64,
        base_scale: f64,
        chordal_error: f64,
        angular_error: f64,
        allow_null_base_scale: bool,
    ) -> Result<Self, &'static str> {
        let base_parameter =
            FiniteReal::new(base_parameter).ok_or("base_parameter: must be finite")?;
        let (base_scale, base_scale_assumed) = if base_scale == MISSING_PARAMETER {
            if allow_null_base_scale {
                (
                    NonZeroReal::new(1.0).ok_or("base_scale: must be finite and nonzero")?,
                    true,
                )
            } else {
                return Err("base_scale: must not be the null real sentinel");
            }
        } else {
            (
                NonZeroReal::new(base_scale).ok_or("base_scale: must be finite and nonzero")?,
                false,
            )
        };
        let chordal_error = if chordal_error == MISSING_PARAMETER {
            None
        } else {
            Some(
                FiniteReal::new(chordal_error)
                    .and_then(NonNegativeReal::from_finite)
                    .ok_or("chordal_error: must be finite and non-negative")?,
            )
        };
        let angular_error =
            FiniteReal::new(angular_error).ok_or("angular_error: must be finite")?;
        Ok(Self {
            base_parameter,
            base_scale,
            base_scale_assumed,
            chordal_error,
            angular_error,
        })
    }
    /// The native parameter of the first chart sample.
    pub fn base_parameter(self) -> f64 {
        self.base_parameter.get()
    }
    /// The native parameter increment per metre of chart chord.
    pub fn base_scale(self) -> f64 {
        self.base_scale.get()
    }
    /// Whether `base_scale` was absent (`MISSING_PARAMETER`) and assumed to be `1.0`.
    pub fn base_scale_assumed(self) -> bool {
        self.base_scale_assumed
    }
    /// The metre chordal error of the chart; `None` for the null value.
    pub fn chordal_error(self) -> Option<NonNegativeReal> {
        self.chordal_error
    }
    /// The metre chordal error in millimetres, as the fit tolerance of the
    /// solved chart; `None` for a null chordal error. A non-negative error
    /// stays non-negative after the conversion, so only an error that
    /// overflows has no tolerance.
    pub fn fit_tolerance(self) -> Result<Option<FitTolerance>, FitToleranceOverflow> {
        self.chordal_error
            .map(|error| {
                FitTolerance::from(error)
                    .scaled(PositiveReal::from(Magnification::MILLIMETERS_PER_METER))
                    .ok_or(FitToleranceOverflow)
            })
            .transpose()
    }
    /// The finite angular chordal error of the chart.
    pub fn angular_error(self) -> f64 {
        self.angular_error.get()
    }
}

#[derive(Debug, Clone, PartialEq)]
enum SourceEncoding {
    Xyz3 {
        points: Vec<FinitePoint3>,
    },
    Ext11 {
        samples: cadmpeg_core::nonempty::NonEmpty<(FinitePoint3, FiniteReal)>,
        support_uv: super::SupportUv,
    },
}

/// A nonempty finite source point lane with its Hvec layout fields.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceChartData {
    encoding: SourceEncoding,
    count: u32,
}
impl SourceChartData {
    #[cfg(any(test, feature = "test-support"))]
    /// The two optional support UV lanes, cloned.
    #[cfg(any(test, feature = "test-support"))]
    pub fn support_uv(&self) -> super::SupportUv {
        match &self.encoding {
            SourceEncoding::Xyz3 { .. } => [None, None],
            SourceEncoding::Ext11 { support_uv, .. } => support_uv.clone(),
        }
    }

    fn point_count(points: &[Point3]) -> Result<u32, &'static str> {
        if points.is_empty() {
            return Err("points: at least one point required");
        }
        u32::try_from(points.len()).map_err(|_| "points: count exceeds u32")
    }

    /// Admit a three-coordinate chart point lane.
    pub fn xyz3(points: Vec<Point3>) -> Result<Self, &'static str> {
        let count = Self::point_count(&points)?;
        let mut checked = Vec::new();
        for point in points {
            checked.push(FinitePoint3::new(point).ok_or("points: coordinates must be finite")?);
        }
        Ok(Self {
            count,
            encoding: SourceEncoding::Xyz3 { points: checked },
        })
    }

    /// Admit an eleven-scalar chart point lane with two support UV lanes.
    pub fn ext11(
        points: Vec<Point3>,
        parameters: Vec<f64>,
        support_uv: [Option<Vec<[f64; 2]>>; 2],
    ) -> Result<Self, &'static str> {
        let [first, second] = support_uv.map(|lane| {
            lane.map(|values| {
                super::SupportUvLane::from_present_values(values)
                    .ok_or("ext_support_uv: finite present parameter values required")
            })
            .transpose()
        });
        let support_uv: super::SupportUv = [first?, second?];
        let count = Self::point_count(&points)?;
        if parameters.len() != points.len() {
            return Err("native_parameters: one value per point required");
        }
        if support_uv
            .iter()
            .flatten()
            .any(|lane| lane.as_slice().len() != points.len())
        {
            return Err("ext_support_uv: one pair per point required");
        }
        let mut samples = Vec::<(FinitePoint3, FiniteReal)>::new();
        for (point, parameter) in points.into_iter().zip(parameters) {
            let point = FinitePoint3::new(point).ok_or("points: coordinates must be finite")?;
            let parameter = FiniteReal::new(parameter)
                .ok_or("native_parameters: finite strictly increasing values required")?;
            if samples
                .last()
                .is_some_and(|previous| parameter <= previous.1)
            {
                return Err("native_parameters: finite strictly increasing values required");
            }
            samples.push((point, parameter));
        }
        let samples = cadmpeg_core::nonempty::NonEmpty::from_admitted_vec(samples)
            .ok_or("points: at least one point required")?;
        Ok(Self {
            count,
            encoding: SourceEncoding::Ext11 {
                samples,
                support_uv,
            },
        })
    }

    /// Every model-space source point.
    #[cfg(any(test, feature = "test-support"))]
    pub fn points(&self) -> Vec<Point3> {
        match &self.encoding {
            SourceEncoding::Xyz3 { points } => points.iter().map(|point| point.get()).collect(),
            SourceEncoding::Ext11 { samples, .. } => {
                samples.iter().map(|sample| sample.0.get()).collect()
            }
        }
    }
    /// The model-space point at `index`.
    pub fn point_at(&self, index: usize) -> Option<Point3> {
        match &self.encoding {
            SourceEncoding::Xyz3 { points } => points.get(index).map(|point| point.get()),
            SourceEncoding::Ext11 { samples, .. } => {
                samples.get(index).map(|sample| sample.0.get())
            }
        }
    }

    /// The native parameter at `index` in an extended chart lane.
    pub fn native_parameter_at(&self, index: usize) -> Option<f64> {
        match &self.encoding {
            SourceEncoding::Xyz3 { .. } => None,
            SourceEncoding::Ext11 { samples, .. } => {
                samples.get(index).map(|sample| sample.1.get())
            }
        }
    }

    /// The two optional support UV lanes, borrowed.
    pub fn support_uv_ref(&self) -> [Option<&super::SupportUvLane>; 2] {
        match &self.encoding {
            SourceEncoding::Xyz3 { .. } => [None, None],
            SourceEncoding::Ext11 { support_uv, .. } => support_uv.each_ref().map(Option::as_ref),
        }
    }
    /// The number of admitted source points.
    pub fn count(&self) -> u32 {
        self.count
    }
    /// The Hvec layout of the source points.
    pub fn point_layout(&self) -> super::ChartPointLayout {
        match self.encoding {
            SourceEncoding::Xyz3 { .. } => super::ChartPointLayout::Xyz3,
            SourceEncoding::Ext11 { .. } => super::ChartPointLayout::Ext11,
        }
    }
    /// The native parameters of an extended chart lane.
    #[cfg(any(test, feature = "test-support"))]
    pub fn native_parameters(&self) -> Option<Vec<f64>> {
        match &self.encoding {
            SourceEncoding::Xyz3 { .. } => None,
            SourceEncoding::Ext11 { samples, .. } => {
                Some(samples.iter().map(|sample| sample.1.get()).collect())
            }
        }
    }

    pub(super) fn into_samples(
        self,
        preamble: ChartPreamble,
    ) -> Option<(ChartSamples, super::SupportUv)> {
        match self.encoding {
            SourceEncoding::Xyz3 { points } => {
                ChartSamples::from_xyz3(points, preamble).map(|samples| (samples, [None, None]))
            }
            SourceEncoding::Ext11 {
                samples,
                support_uv,
            } => {
                if samples.len() < 2
                    || !samples
                        .iter()
                        .zip(samples.iter().skip(1))
                        .any(|(a, b)| a.0 != b.0)
                {
                    return None;
                }
                Some((ChartSamples { samples }, support_uv))
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{ChartPreamble, SourceChartData, MISSING_PARAMETER};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::NonNegativeReal;

    /// The chordal error is admitted non-negative once; its millimetre fit
    /// tolerance is refused only when the conversion overflows.
    #[test]
    fn a_chart_fit_tolerance_is_the_millimetre_chordal_error() {
        for value in [-1.0, f64::NAN, f64::INFINITY] {
            let err = ChartPreamble::new(0.0, 1.0, value, 0.0).unwrap_err();
            assert!(err.contains("chordal_error"), "{value}: {err}");
        }
        let get = |preamble: ChartPreamble| {
            preamble.fit_tolerance().map(|tolerance| {
                tolerance.map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
            })
        };
        let exact = ChartPreamble::new(0.0, 1.0, 0.0, 0.0).unwrap();
        assert_eq!(get(exact), Ok(Some(0.0)));
        let preamble = ChartPreamble::new(0.0, 1.0, 1.0e-5, 0.0).unwrap();
        assert_eq!(
            preamble.chordal_error().map(NonNegativeReal::get),
            Some(1.0e-5)
        );
        assert_eq!(get(preamble), Ok(Some(1.0e-5 * 1000.0)));
        let tiny = ChartPreamble::new(0.0, 1.0, f64::from_bits(1), 0.0).unwrap();
        assert!(get(tiny).is_ok_and(|tolerance| tolerance.is_some_and(|tolerance| tolerance > 0.0)));
        let huge = ChartPreamble::new(0.0, 1.0, f64::MAX, 0.0).unwrap();
        assert_eq!(huge.fit_tolerance(), Err(super::FitToleranceOverflow));
    }

    /// The null real in the chordal-error slot states no chordal error.
    #[test]
    fn a_null_chordal_error_states_no_fit_tolerance() {
        let preamble = ChartPreamble::new(0.0, 1.0, MISSING_PARAMETER, 0.0).unwrap();
        assert_eq!(preamble.chordal_error(), None);
        assert_eq!(preamble.fit_tolerance(), Ok(None));
    }

    #[test]
    fn chart_preamble_rejects_null_and_zero_or_non_finite_base_scale() {
        for scale in [
            MISSING_PARAMETER,
            0.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let err = ChartPreamble::new(0.0, scale, 0.01, 0.0).unwrap_err();
            assert!(err.contains("base_scale"), "{scale}: {err}");
        }
        assert!(ChartPreamble::new(0.0, 1.0, 0.01, 0.0).is_ok());
        assert!(ChartPreamble::new(0.0, -2.0, 0.01, 0.0).is_ok());
    }

    #[test]
    fn new_allowing_null_base_scale_defaults_to_unit_and_marks_assumed() {
        let assumed =
            ChartPreamble::new_allowing_null_base_scale(0.0, MISSING_PARAMETER, 0.01, 0.0).unwrap();
        assert_eq!(assumed.base_scale(), 1.0);
        assert!(assumed.base_scale_assumed());

        let stated = ChartPreamble::new_allowing_null_base_scale(0.0, -2.0, 0.01, 0.0).unwrap();
        assert_eq!(stated.base_scale(), -2.0);
        assert!(!stated.base_scale_assumed());

        for bad in [0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let err = ChartPreamble::new_allowing_null_base_scale(0.0, bad, 0.01, 0.0).unwrap_err();
            assert!(err.contains("base_scale"), "{bad}: {err}");
        }
    }

    #[test]
    fn chart_samples_require_paired_values_and_two_endpoints() {
        let points = vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
        let make_samples = |points, parameters| {
            SourceChartData::ext11(points, parameters, [None, None]).and_then(|data| {
                data.into_samples(ChartPreamble::new(0.0, 1.0, 0.01, 0.0).unwrap())
                    .map(|pair| pair.0)
                    .ok_or("points: carrier requires two distinct points")
            })
        };
        assert!(make_samples(Vec::new(), Vec::new())
            .unwrap_err()
            .contains("points"));
        assert!(make_samples(vec![points[0]], vec![0.0])
            .unwrap_err()
            .contains("points"));
        assert!(make_samples(points.clone(), vec![0.0])
            .unwrap_err()
            .contains("native_parameters"));
        assert!(make_samples(points.clone(), vec![0.0, 1.0, 2.0])
            .unwrap_err()
            .contains("native_parameters"));
        let samples = make_samples(points.clone(), vec![2.0, 5.0]).unwrap();
        assert_eq!(samples.points(), points);
        assert_eq!(samples.parameters(), [2.0, 5.0]);
        assert_eq!(samples.endpoints(), [points[0], points[1]]);
        assert_eq!(samples.parameter_range(), [2.0, 5.0]);
    }
    #[test]
    fn source_layouts_own_parameter_and_uv_constraints() {
        let points = vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
        let coincident = SourceChartData::xyz3([points[0]; 2].to_vec()).unwrap();
        assert!(coincident
            .into_samples(ChartPreamble::new(0.0, 1.0, 0.01, 0.0).unwrap())
            .is_none());
        assert!(
            SourceChartData::xyz3(vec![points[0], Point3::new(f64::INFINITY, 0.0, 0.0)])
                .unwrap_err()
                .contains("points")
        );
        assert!(
            SourceChartData::ext11(points.clone(), vec![2.0, 1.0], [None, None])
                .unwrap_err()
                .contains("native_parameters")
        );
        assert!(SourceChartData::ext11(
            points.clone(),
            vec![1.0, 2.0],
            [Some(vec![[0.0; 2]]), None]
        )
        .unwrap_err()
        .contains("ext_support_uv"));
        assert!(SourceChartData::ext11(
            points.clone(),
            vec![1.0, 2.0],
            [Some([[MISSING_PARAMETER; 2]; 2].to_vec()), None]
        )
        .unwrap_err()
        .contains("ext_support_uv"));
        let xyz = SourceChartData::xyz3(points.clone()).unwrap();
        let (samples, uv) = xyz
            .into_samples(ChartPreamble::new(2.0, 1000.0, 0.01, 0.0).unwrap())
            .unwrap();
        assert_eq!(samples.points(), points);
        assert_eq!(samples.parameters(), [2.0, 3.0]);
        assert_eq!(uv, [None, None]);
    }
}

#[cfg(test)]
mod admission_tests {
    use super::{ChartPreamble, ChartSamples};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;

    fn points() -> Vec<FinitePoint3> {
        [0.0, 1000.0, 2000.0]
            .into_iter()
            .map(|x| FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap())
            .collect()
    }

    #[test]
    fn xyz_chart_rejects_overflowed_derived_parameters() {
        let preamble = ChartPreamble::new(0.0, f64::MAX, 0.25, 0.0).unwrap();
        assert!(ChartSamples::from_xyz3(points(), preamble).is_none());
        let preamble = ChartPreamble::new(0.0, 2.0, 0.25, 0.0).unwrap();
        assert_eq!(
            ChartSamples::from_xyz3(points(), preamble)
                .unwrap()
                .parameters(),
            [0.0, 2.0, 4.0]
        );
    }
}
