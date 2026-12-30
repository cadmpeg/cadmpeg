// SPDX-License-Identifier: Apache-2.0
//! AP242 locally refined spline model, validation, independent evaluator, and
//! exact tensor-product conversion.
//!
//! Covers `LOCAL_B_SPLINE`, `LOCALLY_REFINED_SPLINE_{CURVE,SURFACE,VOLUME}`,
//! and their `RATIONAL_LOCALLY_REFINED_SPLINE_*` subtypes (AP242 Editions 2–4;
//! absent from AP242 Edition 1, AP203, and AP214).
//!
//! Basis scaling factors (`constraints_scaling`: `0 < s <= 1`) and rational
//! weights (`weights_positive`: `w > 0`) are stored and validated
//! independently.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::geometry::nurbs::{
    KnotVector, NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::math::Point3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Upper bound on polynomial degree for Cox–de Boor evaluation buffers.
// resource-cap: MAX_LOCAL_BSPLINE_DEGREE = 1
const MAX_LOCAL_BSPLINE_DEGREE: i64 = 64;
/// Tolerance for matching reconstructed tensor-product knot domains.
const EPS_KNOT_DOMAIN: f64 = 1.0e-12;
/// Tolerance for treating basis scaling factors as uniform.
const EPS_UNIFORM_SCALE: f64 = 1.0e-15;

cadmpeg_core::named_optional_field!(deserialize_closed, bool, "closed");
cadmpeg_core::named_optional_field!(deserialize_carrier_id, String, "carrier_id");
cadmpeg_core::named_optional_field!(
    deserialize_linearly_independent,
    LinearlyIndependentKind,
    "linearly_independent"
);
cadmpeg_core::named_optional_field!(deserialize_self_intersect, bool, "self_intersect");
cadmpeg_core::named_optional_field!(deserialize_weights, Vec<f64>, "weights");

/// Dimension / entity family of a locally refined spline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LocallyRefinedKind {
    Curve,
    Surface,
    Volume,
}

impl LocallyRefinedKind {
    pub(crate) const fn axis_count(self) -> usize {
        match self {
            Self::Curve => 1,
            Self::Surface => 2,
            Self::Volume => 3,
        }
    }

    pub(crate) const fn min_control_points(self) -> usize {
        match self {
            Self::Curve => 2,
            Self::Surface => 4,
            Self::Volume => 8,
        }
    }

    pub(crate) const fn entity_name(self) -> &'static str {
        match self {
            Self::Curve => "LOCALLY_REFINED_SPLINE_CURVE",
            Self::Surface => "LOCALLY_REFINED_SPLINE_SURFACE",
            Self::Volume => "LOCALLY_REFINED_SPLINE_VOLUME",
        }
    }

    pub(crate) const fn rational_entity_name(self) -> &'static str {
        match self {
            Self::Curve => "RATIONAL_LOCALLY_REFINED_SPLINE_CURVE",
            Self::Surface => "RATIONAL_LOCALLY_REFINED_SPLINE_SURFACE",
            Self::Volume => "RATIONAL_LOCALLY_REFINED_SPLINE_VOLUME",
        }
    }

    pub(crate) const fn axis_label(axis: usize) -> &'static str {
        match axis {
            0 => "u",
            1 => "v",
            2 => "w",
            _ => "?",
        }
    }
}

/// STEP `locally_refined_spline_type_enum`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) enum LocallyRefinedSplineType {
    #[serde(rename = "analysis_suitable_t_spline")]
    AnalysisSuitableT,
    #[serde(rename = "hierarchical_b_spline")]
    HierarchicalB,
    #[serde(rename = "lr_b_spline")]
    LrB,
    #[serde(rename = "semi_standard_t_spline")]
    SemiStandardT,
    #[serde(rename = "standard_t_spline")]
    StandardT,
}

impl LocallyRefinedSplineType {
    pub(crate) fn from_token(token: &str) -> Option<Self> {
        match token.to_ascii_uppercase().as_str() {
            "ANALYSIS_SUITABLE_T_SPLINE" => Some(Self::AnalysisSuitableT),
            "HIERARCHICAL_B_SPLINE" => Some(Self::HierarchicalB),
            "LR_B_SPLINE" => Some(Self::LrB),
            "SEMI_STANDARD_T_SPLINE" => Some(Self::SemiStandardT),
            "STANDARD_T_SPLINE" => Some(Self::StandardT),
            _ => None,
        }
    }

    pub(crate) const fn token(self) -> &'static str {
        match self {
            Self::AnalysisSuitableT => "ANALYSIS_SUITABLE_T_SPLINE",
            Self::HierarchicalB => "HIERARCHICAL_B_SPLINE",
            Self::LrB => "LR_B_SPLINE",
            Self::SemiStandardT => "SEMI_STANDARD_T_SPLINE",
            Self::StandardT => "STANDARD_T_SPLINE",
        }
    }
}

/// STEP `linearly_independent_enum`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LinearlyIndependentKind {
    Independent,
    NotIndependent,
    NotTested,
}

impl LinearlyIndependentKind {
    pub(crate) fn from_token(token: &str) -> Option<Self> {
        match token.to_ascii_uppercase().as_str() {
            "INDEPENDENT" => Some(Self::Independent),
            "NOT_INDEPENDENT" => Some(Self::NotIndependent),
            "NOT_TESTED" => Some(Self::NotTested),
            _ => None,
        }
    }

    pub(crate) const fn token(self) -> &'static str {
        match self {
            Self::Independent => "INDEPENDENT",
            Self::NotIndependent => "NOT_INDEPENDENT",
            Self::NotTested => "NOT_TESTED",
        }
    }
}

/// One STEP `LOCAL_B_SPLINE` basis function along a single parameter axis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LocalBSplineBasis {
    /// Optional Part 21 name label.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) name: String,
    /// Polynomial degree (`>= 1`).
    pub(crate) degree: i64,
    /// 1-based strictly increasing indices into the parent axis's `knot_values`.
    pub(crate) knots: Vec<i64>,
    /// Multiplicity for each knot index (`sum == degree + 2`).
    pub(crate) multiplicities: Vec<i64>,
}

impl LocalBSplineBasis {
    /// Expands this basis's `(knots, multiplicities)` into its local knot
    /// vector of length `degree + 2` using the parent axis's `knot_values`.
    pub(crate) fn expand_knots(&self, axis_knots: &[f64]) -> Option<Vec<f64>> {
        if self.degree < 1 || self.knots.len() < 2 || self.knots.len() != self.multiplicities.len()
        {
            return None;
        }
        let expected_len = usize::try_from(self.degree.checked_add(2)?).ok()?;
        let mut expanded = Vec::with_capacity(expected_len);
        for (&knot_idx, &mult) in self.knots.iter().zip(&self.multiplicities) {
            if knot_idx < 1 || mult < 1 {
                return None;
            }
            let zero_based = usize::try_from(knot_idx.checked_sub(1_i64)?).ok()?;
            let knot_val = *axis_knots.get(zero_based)?;
            if !knot_val.is_finite() {
                return None;
            }
            let mult_usize = usize::try_from(mult).ok()?;
            for _ in 0..mult_usize {
                if expanded.len() >= expected_len {
                    return None;
                }
                expanded.push(knot_val);
            }
        }
        (expanded.len() == expected_len).then_some(expanded)
    }

    /// Returns the `[min, max]` parameter support interval of this basis.
    #[cfg(test)]
    pub(crate) fn support_interval(&self, axis_knots: &[f64]) -> Option<[f64; 2]> {
        let first_idx = usize::try_from(self.knots.first()?.checked_sub(1)?).ok()?;
        let last_idx = usize::try_from(self.knots.last()?.checked_sub(1)?).ok()?;
        let lo = *axis_knots.get(first_idx)?;
        let hi = *axis_knots.get(last_idx)?;
        (lo.is_finite() && hi.is_finite() && lo <= hi).then_some([lo, hi])
    }

    /// Evaluates this single local B-spline basis function at parameter `u`
    /// using the Cox–de Boor recursion.
    ///
    /// The right endpoint of a basis is closed **only** when it coincides with
    /// the owning spline's upper domain bound `domain[1]`. Interior local
    /// bases therefore remain strictly zero at their right support boundary.
    pub(crate) fn eval(&self, axis_knots: &[f64], domain: [f64; 2], u: f64) -> Option<f64> {
        if !u.is_finite() || !domain[0].is_finite() || !domain[1].is_finite() {
            return None;
        }
        let local = self.expand_knots(axis_knots)?;
        let degree = usize::try_from(self.degree).ok()?;
        if self.degree > MAX_LOCAL_BSPLINE_DEGREE {
            return None;
        }
        let m = local.len(); // degree + 2
        if Some(m) != degree.checked_add(2_usize) {
            return None;
        }
        let last_knot = *local.last()?;
        if u < local[0] || u > last_knot {
            return Some(0.0);
        }
        if u == last_knot && last_knot < domain[1] {
            return Some(0.0);
        }
        let at_domain_end = u == domain[1] && last_knot == domain[1];
        let span_count = m.checked_sub(1_usize)?;
        let mut values = Vec::with_capacity(span_count);
        for pair in local.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let val = if a < b && ((a <= u && u < b) || (at_domain_end && b == domain[1])) {
                1.0
            } else {
                0.0
            };
            values.push(val);
        }
        for k in 1..=degree {
            let len = span_count.checked_sub(k)?;
            let mut next = Vec::with_capacity(len);
            for j in 0..len {
                let jk = j.checked_add(k)?;
                let j1 = j.checked_add(1_usize)?;
                let jk1 = jk.checked_add(1_usize)?;
                let d1 = local[jk] - local[j];
                let d2 = local[jk1] - local[j1];
                let mut sum = 0.0;
                if d1 > 0.0 {
                    sum += ((u - local[j]) / d1) * values[j];
                }
                if d2 > 0.0 {
                    sum += ((local[jk1] - u) / d2) * values[j1];
                }
                next.push(sum);
            }
            values = next;
        }
        Some(values[0])
    }
}

/// One parameter axis of a locally refined spline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LocallyRefinedAxis {
    /// Strictly increasing global knot values (`spline_knot_values`).
    pub(crate) knot_values: Vec<f64>,
    /// One `LOCAL_B_SPLINE` basis function per control point along this axis.
    pub(crate) b_splines: Vec<LocalBSplineBasis>,
    /// Parameter domain `[min, max]` along this axis.
    pub(crate) domain: [f64; 2],
    /// Closedness flag (`.T.`/`.F.` -> `Some`, `.U.` -> `None`); absent for volumes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_closed"
    )]
    pub(crate) closed: Option<bool>,
}

/// One validated constraint violation with exact position information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocallyRefinedIssue {
    pub(crate) rule: &'static str,
    pub(crate) position: String,
    pub(crate) message: String,
}

impl std::fmt::Display for LocallyRefinedIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at {}: {}", self.rule, self.position, self.message)
    }
}

/// Typed native record stored under `native.step.locally_refined_splines`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepLocallyRefinedSplineRecord {
    /// Stable record identity (`step:data:locally-refined-spline#<id>`).
    pub(crate) id: Identity,
    /// Original STEP entity id (`#id`).
    pub(crate) source_entity: u64,
    /// Part 21 `name` attribute.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) name: String,
    /// Curve, surface, or volume.
    pub(crate) kind: LocallyRefinedKind,
    /// Linked neutral carrier id (`step:data:curve#<id>` or `step:data:surface#<id>`),
    /// if any. `None` for volumes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_carrier_id"
    )]
    pub(crate) carrier_id: Option<String>,
    /// `locally_refined_spline_type_enum`.
    pub(crate) spline_type: LocallyRefinedSplineType,
    /// `linearly_independent_enum` (present for surfaces and volumes).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_linearly_independent"
    )]
    pub(crate) linearly_independent: Option<LinearlyIndependentKind>,
    /// `self_intersect` logical flag (present for curves and surfaces).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_self_intersect"
    )]
    pub(crate) self_intersect: Option<bool>,
    /// Parameter axes: 1 for curve, 2 for surface, 3 for volume.
    pub(crate) axes: Vec<LocallyRefinedAxis>,
    /// Control points in millimetres.
    pub(crate) control_points: Vec<[f64; 3]>,
    /// Basis scaling factors (`0 < s <= 1`), strictly distinct from `weights`.
    pub(crate) scaling_factors: Vec<f64>,
    /// Rational weights (`w > 0`), present iff the entity is rational.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_weights"
    )]
    pub(crate) weights: Option<Vec<f64>>,
    /// Associated CADIR face ids referencing this surface.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) associated_faces: Vec<String>,
    /// Associated CADIR PMI ids targeting this surface/curve or its faces.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) associated_pmi: Vec<String>,
}

/// Validates a single `LOCAL_B_SPLINE` basis against the parent axis's global
/// knot table length, reporting exact item positions for every violation.
pub(crate) fn validate_local_basis(
    basis: &LocalBSplineBasis,
    axis_label: &str,
    basis_index: usize,
    global_knot_count: usize,
    issues: &mut Vec<LocallyRefinedIssue>,
) {
    let pos = format!("{axis_label}_b_splines[{basis_index}]");
    if basis.degree < 1 {
        issues.push(LocallyRefinedIssue {
            rule: "LOCAL_B_SPLINE.WR1",
            position: format!("{pos}.degree"),
            message: format!("degree must be >= 1, got {}", basis.degree),
        });
    }
    if basis.knots.len() < 2 {
        issues.push(LocallyRefinedIssue {
            rule: "LOCAL_B_SPLINE.WR2",
            position: format!("{pos}.knots"),
            message: format!(
                "knots must contain at least 2 indices, got {}",
                basis.knots.len()
            ),
        });
    }
    if basis.knots.len() != basis.multiplicities.len() {
        issues.push(LocallyRefinedIssue {
            rule: "LOCAL_B_SPLINE.WR2",
            position: pos.clone(),
            message: format!(
                "knots length ({}) must equal multiplicities length ({})",
                basis.knots.len(),
                basis.multiplicities.len()
            ),
        });
    }
    let mut mult_sum: i64 = 0;
    let mut prev_knot: Option<i64> = None;
    let len = basis.knots.len();
    for (k_pos, (&knot_idx, &mult)) in basis.knots.iter().zip(&basis.multiplicities).enumerate() {
        if knot_idx < 1
            || usize::try_from(knot_idx)
                .ok()
                .is_none_or(|i| i > global_knot_count)
        {
            issues.push(LocallyRefinedIssue {
                rule: "constraints_param_local_b_spline",
                position: format!("{pos}.knots[{k_pos}]"),
                message: format!("knot index {knot_idx} is out of range 1..={global_knot_count}"),
            });
        }
        if let Some(prev) = prev_knot {
            if knot_idx <= prev {
                issues.push(LocallyRefinedIssue {
                    rule: "constraints_param_local_b_spline",
                    position: format!("{pos}.knots[{k_pos}]"),
                    message: format!("knot index {knot_idx} must strictly exceed previous {prev}"),
                });
            }
        }
        prev_knot = Some(knot_idx);
        let max_mult = if k_pos == 0 || k_pos.checked_add(1_usize) == Some(len) {
            basis.degree.checked_add(1)
        } else {
            Some(basis.degree)
        };
        if mult < 1 || (basis.degree >= 1 && max_mult.is_none_or(|max| mult > max)) {
            let max_label = max_mult.map_or_else(|| "overflow".to_owned(), |max| max.to_string());
            issues.push(LocallyRefinedIssue {
                rule: "constraints_param_local_b_spline",
                position: format!("{pos}.multiplicities[{k_pos}]"),
                message: format!(
                    "multiplicity {mult} is out of range 1..={max_label} for degree {}",
                    basis.degree
                ),
            });
        }
        match mult_sum.checked_add(mult) {
            Some(next) => mult_sum = next,
            None => {
                issues.push(LocallyRefinedIssue {
                    rule: "constraints_param_local_b_spline",
                    position: format!("{pos}.multiplicities[{k_pos}]"),
                    message: "multiplicity sum overflows i64".to_owned(),
                });
                return;
            }
        }
    }
    if basis.degree >= 1 && basis.knots.len() == basis.multiplicities.len() {
        let Some(expected) = basis.degree.checked_add(2) else {
            issues.push(LocallyRefinedIssue {
                rule: "constraints_param_local_b_spline",
                position: format!("{pos}.degree"),
                message: "degree + 2 overflows i64".to_owned(),
            });
            return;
        };
        if mult_sum != expected {
            issues.push(LocallyRefinedIssue {
                rule: "constraints_param_local_b_spline",
                position: format!("{pos}.multiplicities"),
                message: format!(
                    "sum of multiplicities ({mult_sum}) must equal degree + 2 ({expected})"
                ),
            });
        }
    }
}

/// Validates AP242 `constraints_scaling`: every factor must be finite and in `(0.0, 1.0]`.
pub(crate) fn validate_scaling_factors(
    scaling_factors: &[f64],
    expected_count: usize,
    issues: &mut Vec<LocallyRefinedIssue>,
) {
    if scaling_factors.len() != expected_count {
        issues.push(LocallyRefinedIssue {
            rule: "scaling_factors.size",
            position: "scaling_factors".to_owned(),
            message: format!(
                "scaling_factors length ({}) must equal control_points_list length ({expected_count})",
                scaling_factors.len()
            ),
        });
    }
    for (idx, &factor) in scaling_factors.iter().enumerate() {
        if !factor.is_finite() || factor <= 0.0 || factor > 1.0 {
            issues.push(LocallyRefinedIssue {
                rule: "constraints_scaling",
                position: format!("scaling_factors[{idx}]"),
                message: format!("scaling factor {factor} must be finite and in (0.0, 1.0]"),
            });
        }
    }
}

/// Validates AP242 `weights_positive`: every rational weight must be finite and `> 0.0`.
/// Unlike `scaling_factors`, rational weights have no upper bound of `1.0`.
pub(crate) fn validate_weights(
    weights: &[f64],
    expected_count: usize,
    issues: &mut Vec<LocallyRefinedIssue>,
) {
    if weights.len() != expected_count {
        issues.push(LocallyRefinedIssue {
            rule: "weights_data.size",
            position: "weights_data".to_owned(),
            message: format!(
                "weights_data length ({}) must equal control_points_list length ({expected_count})",
                weights.len()
            ),
        });
    }
    for (idx, &weight) in weights.iter().enumerate() {
        if !weight.is_finite() || weight <= 0.0 {
            issues.push(LocallyRefinedIssue {
                rule: "weights_positive",
                position: format!("weights_data[{idx}]"),
                message: format!("rational weight {weight} must be finite and > 0.0"),
            });
        }
    }
}

/// Validates AP242 `spline_knot_values`: finite, length >= 2, strictly increasing.
pub(crate) fn validate_knot_values(
    knots: &[f64],
    position: &str,
    issues: &mut Vec<LocallyRefinedIssue>,
) {
    if knots.len() < 2 {
        issues.push(LocallyRefinedIssue {
            rule: "spline_knot_values.WR1",
            position: position.to_owned(),
            message: format!(
                "knot list must have at least 2 entries, got {}",
                knots.len()
            ),
        });
    }
    for (idx, &val) in knots.iter().enumerate() {
        if !val.is_finite() {
            issues.push(LocallyRefinedIssue {
                rule: "spline_knot_values.WR1",
                position: format!("{position}[{idx}]"),
                message: format!("knot value {val} is not finite"),
            });
        }
        if let Some(prev_idx) = idx.checked_sub(1_usize) {
            let prev = knots[prev_idx];
            if prev.is_finite() && val.is_finite() && val <= prev {
                issues.push(LocallyRefinedIssue {
                    rule: "spline_knot_values.WR1",
                    position: format!("{position}[{idx}]"),
                    message: format!("knot value {val} must strictly exceed previous {prev}"),
                });
            }
        }
    }
}

/// Validates a domain interval `[lo, hi]`: finite and strictly increasing.
pub(crate) fn validate_domain(
    domain: [f64; 2],
    position: &str,
    issues: &mut Vec<LocallyRefinedIssue>,
) {
    if !domain[0].is_finite() || !domain[1].is_finite() || domain[0] >= domain[1] {
        issues.push(LocallyRefinedIssue {
            rule: "domain.increasing",
            position: position.to_owned(),
            message: format!(
                "domain [{}, {}] must be finite and strictly increasing",
                domain[0], domain[1]
            ),
        });
    }
}

impl StepLocallyRefinedSplineRecord {
    /// Runs every AP242 local constraint check on this record, returning all
    /// violations with their exact field/element positions.
    pub(crate) fn validate(&self) -> Vec<LocallyRefinedIssue> {
        let mut issues = Vec::new();
        let expected_axes = self.kind.axis_count();
        if self.axes.len() != expected_axes {
            issues.push(LocallyRefinedIssue {
                rule: "axes.count",
                position: "axes".to_owned(),
                message: format!(
                    "{} requires {expected_axes} parameter axes, got {}",
                    self.kind.entity_name(),
                    self.axes.len()
                ),
            });
        }
        let cp_count = self.control_points.len();
        let min_cp = self.kind.min_control_points();
        if cp_count < min_cp {
            issues.push(LocallyRefinedIssue {
                rule: "control_points_list.min_size",
                position: "control_points_list".to_owned(),
                message: format!(
                    "{} requires at least {min_cp} control points, got {cp_count}",
                    self.kind.entity_name()
                ),
            });
        }
        for (idx, point) in self.control_points.iter().enumerate() {
            if !point.iter().all(|c| c.is_finite()) {
                issues.push(LocallyRefinedIssue {
                    rule: "control_points_list.finite",
                    position: format!("control_points_list[{idx}]"),
                    message: "control point coordinate is not finite".to_owned(),
                });
            }
        }
        for (axis_idx, axis) in self.axes.iter().enumerate() {
            let label = LocallyRefinedKind::axis_label(axis_idx);
            let knot_field = if self.kind == LocallyRefinedKind::Curve {
                "knot_values".to_owned()
            } else {
                format!("{label}_knots")
            };
            validate_knot_values(&axis.knot_values, &knot_field, &mut issues);
            let domain_field = if self.kind == LocallyRefinedKind::Curve {
                "domain".to_owned()
            } else {
                format!("domain[{axis_idx}]")
            };
            validate_domain(axis.domain, &domain_field, &mut issues);
            if axis.b_splines.len() != cp_count {
                issues.push(LocallyRefinedIssue {
                    rule: "b_splines.size",
                    position: format!("{label}_b_splines"),
                    message: format!(
                        "{label}_b_splines length ({}) must equal control_points_list length ({cp_count})",
                        axis.b_splines.len()
                    ),
                });
            }
            for (basis_idx, basis) in axis.b_splines.iter().enumerate() {
                validate_local_basis(basis, label, basis_idx, axis.knot_values.len(), &mut issues);
            }
        }
        validate_scaling_factors(&self.scaling_factors, cp_count, &mut issues);
        if let Some(weights) = &self.weights {
            validate_weights(weights, cp_count, &mut issues);
        }
        issues
    }

    /// Returns the per-axis support intervals `[min, max]` of basis `basis_index`.
    #[cfg(test)]
    pub(crate) fn basis_support(&self, basis_index: usize) -> Option<Vec<[f64; 2]>> {
        let mut intervals = Vec::with_capacity(self.axes.len());
        for axis in &self.axes {
            let basis = axis.b_splines.get(basis_index)?;
            intervals.push(basis.support_interval(&axis.knot_values)?);
        }
        Some(intervals)
    }

    /// Returns whether `params` lies strictly inside or on the boundary of
    /// basis `basis_index`'s support box (respecting the interior right-end
    /// exclusion).
    #[cfg(test)]
    pub(crate) fn is_in_support(&self, basis_index: usize, params: &[f64]) -> bool {
        if params.len() != self.axes.len() {
            return false;
        }
        for (axis, &p) in self.axes.iter().zip(params) {
            let Some(basis) = axis.b_splines.get(basis_index) else {
                return false;
            };
            let Some([lo, hi]) = basis.support_interval(&axis.knot_values) else {
                return false;
            };
            if p < lo || p > hi {
                return false;
            }
            if p == hi && hi < axis.domain[1] {
                return false;
            }
        }
        true
    }

    /// Independent curve evaluator at parameter `u`.
    pub(crate) fn eval_curve(&self, u: f64) -> Option<[f64; 3]> {
        if self.kind != LocallyRefinedKind::Curve || self.axes.len() != 1 {
            return None;
        }
        self.eval_params(&[u])
    }

    /// Independent surface evaluator at parameters `(u, v)`.
    pub(crate) fn eval_surface(&self, u: f64, v: f64) -> Option<[f64; 3]> {
        if self.kind != LocallyRefinedKind::Surface || self.axes.len() != 2 {
            return None;
        }
        self.eval_params(&[u, v])
    }

    /// Independent volume evaluator at parameters `(u, v, w)`.
    #[cfg(test)]
    pub(crate) fn eval_volume(&self, u: f64, v: f64, w: f64) -> Option<[f64; 3]> {
        if self.kind != LocallyRefinedKind::Volume || self.axes.len() != 3 {
            return None;
        }
        self.eval_params(&[u, v, w])
    }

    /// Evaluates the locally refined spline of any dimension `1..=3` at `params`.
    pub(crate) fn eval_params(&self, params: &[f64]) -> Option<[f64; 3]> {
        if params.len() != self.axes.len() || self.control_points.is_empty() {
            return None;
        }
        let cp_count = self.control_points.len();
        if self.scaling_factors.len() != cp_count {
            return None;
        }
        if let Some(weights) = &self.weights {
            if weights.len() != cp_count {
                return None;
            }
        }
        let mut numer = [0.0_f64; 3];
        let mut denom = 0.0_f64;
        for i in 0..cp_count {
            let scale = self.scaling_factors[i];
            if !scale.is_finite() || scale <= 0.0 {
                return None;
            }
            let weight = self.weights.as_ref().map_or(1.0, |w| w[i]);
            if !weight.is_finite() || weight <= 0.0 {
                return None;
            }
            let mut basis_prod = 1.0_f64;
            for (axis, &p) in self.axes.iter().zip(params) {
                let basis = axis.b_splines.get(i)?;
                let val = basis.eval(&axis.knot_values, axis.domain, p)?;
                if val == 0.0 {
                    basis_prod = 0.0;
                    break;
                }
                basis_prod *= val;
            }
            if basis_prod == 0.0 {
                continue;
            }
            let coeff = scale * weight * basis_prod;
            let pole = self.control_points[i];
            numer[0] += coeff * pole[0];
            numer[1] += coeff * pole[1];
            numer[2] += coeff * pole[2];
            denom += coeff;
        }
        if denom <= 0.0 || !denom.is_finite() {
            return None;
        }
        Some([numer[0] / denom, numer[1] / denom, numer[2] / denom])
    }

    /// Returns whether all scaling factors are equal (so uniform positive
    /// scaling cancels in the normalized quotient without changing editability
    /// semantics on a tensor-product grid).
    fn has_uniform_scaling(&self) -> bool {
        let Some(&first) = self.scaling_factors.first() else {
            return false;
        };
        first.is_finite()
            && first > 0.0
            && self
                .scaling_factors
                .iter()
                .all(|&s| (s - first).abs() <= EPS_UNIFORM_SCALE)
    }

    /// Converts a tensor-product-equivalent curve to an **exact** [`NurbsCurve`].
    /// Returns `None` if the curve is genuinely locally refined or uses
    /// non-uniform scaling factors.
    pub(crate) fn to_exact_nurbs_curve(&self) -> Option<NurbsCurve> {
        self.to_nurbs_curve_inner(false)
    }

    /// Converts a tensor-product curve to a shape-preserving [`NurbsCurve`],
    /// folding non-uniform scaling factors into rational weights when needed.
    /// Editability of separate basis scales is NOT preserved by this form.
    pub(crate) fn to_shape_preserving_nurbs_curve(&self) -> Option<NurbsCurve> {
        self.to_nurbs_curve_inner(true)
    }

    fn to_nurbs_curve_inner(&self, fold_scales: bool) -> Option<NurbsCurve> {
        if self.kind != LocallyRefinedKind::Curve || self.axes.len() != 1 {
            return None;
        }
        if !fold_scales && !self.has_uniform_scaling() {
            return None;
        }
        let axis = &self.axes[0];
        let (degree, global_knots, order) = extract_tensor_axis(axis)?;
        if order.len() != self.control_points.len() {
            return None;
        }
        let mut points = Vec::with_capacity(order.len());
        let mut weights = Vec::with_capacity(order.len());
        let need_weights = self.weights.is_some() || !self.has_uniform_scaling();
        for &src in &order {
            points.push(Point3::new(
                self.control_points[src][0],
                self.control_points[src][1],
                self.control_points[src][2],
            ));
            let w = self.weights.as_ref().map_or(1.0, |ws| ws[src]);
            let s = if fold_scales {
                self.scaling_factors[src]
            } else {
                1.0
            };
            weights.push(w * s);
        }
        NurbsCurve::from_lanes(
            degree,
            global_knots,
            points,
            need_weights.then_some(weights),
            axis.closed.unwrap_or(false),
        )
        .ok()
    }

    /// Converts a tensor-product-equivalent surface to an **exact** [`NurbsSurface`].
    /// Returns `None` if the surface has genuine local refinement (e.g. an
    /// interior basis whose knot lines do not span the full patch) or uses
    /// non-uniform scaling factors.
    pub(crate) fn to_exact_nurbs_surface(&self) -> Option<NurbsSurface> {
        self.to_nurbs_surface_inner(false)
    }

    /// Converts a tensor-product surface to a shape-preserving [`NurbsSurface`],
    /// folding non-uniform scaling factors into rational weights when needed.
    /// Editability of separate basis scales is NOT preserved by this form.
    pub(crate) fn to_shape_preserving_nurbs_surface(&self) -> Option<NurbsSurface> {
        self.to_nurbs_surface_inner(true)
    }

    fn to_nurbs_surface_inner(&self, fold_scales: bool) -> Option<NurbsSurface> {
        if self.kind != LocallyRefinedKind::Surface || self.axes.len() != 2 {
            return None;
        }
        if !fold_scales && !self.has_uniform_scaling() {
            return None;
        }
        let (u_degree, u_knots, u_order) = extract_tensor_axis(&self.axes[0])?;
        let (v_degree, v_knots, v_order) = extract_tensor_axis(&self.axes[1])?;
        let u_count = u_order.len();
        let v_count = v_order.len();
        if u_count.checked_mul(v_count)? != self.control_points.len() {
            return None;
        }
        let mut grid: Vec<Vec<Option<usize>>> = (0..u_count)
            .map(|_| (0..v_count).map(|_| None).collect())
            .collect();
        // Match bases by their expanded local knot vectors on both axes.
        let mut u_keys: Vec<Vec<u64>> = Vec::with_capacity(self.control_points.len());
        let mut v_keys: Vec<Vec<u64>> = Vec::with_capacity(self.control_points.len());
        for i in 0..self.control_points.len() {
            u_keys.push(knot_signature(
                &self.axes[0].b_splines[i].expand_knots(&self.axes[0].knot_values)?,
            ));
            v_keys.push(knot_signature(
                &self.axes[1].b_splines[i].expand_knots(&self.axes[1].knot_values)?,
            ));
        }
        let u_lookup: std::collections::BTreeMap<Vec<u64>, usize> = u_order
            .iter()
            .enumerate()
            .map(|(gi, &src)| (u_keys[src].clone(), gi))
            .collect();
        let v_lookup: std::collections::BTreeMap<Vec<u64>, usize> = v_order
            .iter()
            .enumerate()
            .map(|(gj, &src)| (v_keys[src].clone(), gj))
            .collect();
        for i in 0..self.control_points.len() {
            let gi = *u_lookup.get(&u_keys[i])?;
            let gj = *v_lookup.get(&v_keys[i])?;
            if grid[gi][gj].is_some() {
                return None;
            }
            grid[gi][gj] = Some(i);
        }
        let need_weights = self.weights.is_some() || !self.has_uniform_scaling();
        let mut points = Vec::with_capacity(u_count);
        let mut weights = need_weights.then(|| Vec::with_capacity(u_count));
        for row in grid {
            let mut point_row = Vec::with_capacity(v_count);
            let mut weight_row = need_weights.then(|| Vec::with_capacity(v_count));
            for cell in row {
                let src = cell?;
                point_row.push(Point3::new(
                    self.control_points[src][0],
                    self.control_points[src][1],
                    self.control_points[src][2],
                ));
                if let Some(wr) = weight_row.as_mut() {
                    let w = self.weights.as_ref().map_or(1.0, |ws| ws[src]);
                    let s = if fold_scales {
                        self.scaling_factors[src]
                    } else {
                        1.0
                    };
                    wr.push(w * s);
                }
            }
            points.push(point_row);
            if let (Some(ws), Some(wr)) = (weights.as_mut(), weight_row) {
                ws.push(wr);
            }
        }
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(u_degree, u_knots, self.axes[0].closed.unwrap_or(false)),
            NurbsSurfaceAxis::new(v_degree, v_knots, self.axes[1].closed.unwrap_or(false)),
            NurbsSurfaceLanes::new(points, weights),
            false,
        )
        .ok()
    }

    /// Measures maximum sampled Euclidean deviation (mm) between this locally
    /// refined curve and a NURBS curve across the shared parameter domain.
    pub(crate) fn max_curve_deviation(&self, nurbs: &NurbsCurve, samples: u32) -> Option<f64> {
        let axis = self.axes.first()?;
        let [lo, hi] = axis.domain;
        let steps = samples.max(2);
        let mut max_dev = 0.0_f64;
        for s in 0..=steps {
            let t = lo + (hi - lo) * (f64::from(s) / f64::from(steps));
            let a = self.eval_curve(t)?;
            let b = eval_nurbs_curve_local(nurbs, t)?;
            let dist =
                ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
            if dist > max_dev {
                max_dev = dist;
            }
        }
        Some(max_dev)
    }

    /// Measures maximum sampled Euclidean deviation (mm) between this locally
    /// refined surface and a NURBS surface across the shared parameter domain.
    pub(crate) fn max_surface_deviation(
        &self,
        nurbs: &NurbsSurface,
        samples_per_axis: u32,
    ) -> Option<f64> {
        if self.axes.len() != 2 {
            return None;
        }
        let [u0, u1] = self.axes[0].domain;
        let [v0, v1] = self.axes[1].domain;
        let steps = samples_per_axis.max(2);
        let mut max_dev = 0.0_f64;
        for iu in 0..=steps {
            let u = u0 + (u1 - u0) * (f64::from(iu) / f64::from(steps));
            for iv in 0..=steps {
                let v = v0 + (v1 - v0) * (f64::from(iv) / f64::from(steps));
                let a = self.eval_surface(u, v)?;
                let b = eval_nurbs_surface_local(nurbs, u, v)?;
                let dist =
                    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
                if dist > max_dev {
                    max_dev = dist;
                }
            }
        }
        Some(max_dev)
    }
}

fn knot_signature(knots: &[f64]) -> Vec<u64> {
    knots
        .iter()
        .map(|&v| if v == 0.0 { 0.0_f64 } else { v }.to_bits())
        .collect()
}

/// Attempts to recognize a single axis's `LOCAL_B_SPLINE` list as the basis
/// functions of a standard clamped/open tensor-product knot vector.
/// Returns `(degree, global_knot_vector, representative_source_indices_in_order)`.
fn extract_tensor_axis(axis: &LocallyRefinedAxis) -> Option<(u32, KnotVector, Vec<usize>)> {
    let first = axis.b_splines.first()?;
    let degree_i64 = first.degree;
    if degree_i64 < 1 {
        return None;
    }
    let degree = u32::try_from(degree_i64).ok()?;
    let degree_usize = usize::try_from(degree).ok()?;
    if axis.b_splines.iter().any(|b| b.degree != degree_i64) {
        return None;
    }
    // Collect distinct expanded local knot vectors and sort lexicographically.
    let mut distinct: std::collections::BTreeMap<Vec<u64>, (Vec<f64>, usize)> =
        std::collections::BTreeMap::new();
    for (idx, basis) in axis.b_splines.iter().enumerate() {
        let local = basis.expand_knots(&axis.knot_values)?;
        let sig = knot_signature(&local);
        distinct.entry(sig).or_insert((local, idx));
    }
    let mut entries: Vec<(Vec<f64>, usize)> = distinct.into_values().collect();
    entries.sort_by(|a, b| {
        a.0.iter()
            .zip(&b.0)
            .find_map(|(x, y)| x.partial_cmp(y).filter(|o| !o.is_eq()))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let n = entries.len();
    if n <= degree_usize {
        return None;
    }
    // Reconstruct candidate global knot vector from consecutive sliding windows
    // of length `degree + 2`: adjacent basis functions of a standard B-spline
    // share their middle `degree + 1` knots identically!
    let mut global_knots = entries[0].0.clone();
    for pair in entries.windows(2) {
        let prev = &pair[0].0;
        let curr = &pair[1].0;
        if prev[1..] != curr[..=degree_usize] {
            return None;
        }
        global_knots.push(*curr.last()?);
    }
    // Verify global knot vector length `n + degree + 1` and domain match.
    let expected_knots = n.checked_add(degree_usize)?.checked_add(1_usize)?;
    if global_knots.len() != expected_knots {
        return None;
    }
    if (global_knots[degree_usize] - axis.domain[0]).abs() > EPS_KNOT_DOMAIN
        || (global_knots[n] - axis.domain[1]).abs() > EPS_KNOT_DOMAIN
    {
        return None;
    }
    // Also ensure there are no unused interior knots strictly inside the domain
    // that split a basis span (genuine local refinement).
    let used_knots: BTreeSet<u64> = global_knots
        .iter()
        .map(|&v| if v == 0.0 { 0.0_f64 } else { v }.to_bits())
        .collect();
    if axis.knot_values.iter().any(|&v| {
        v > axis.domain[0]
            && v < axis.domain[1]
            && !used_knots.contains(&if v == 0.0 { 0.0_f64 } else { v }.to_bits())
    }) {
        return None;
    }
    let knots = KnotVector::new(global_knots).ok()?;
    let order = entries.into_iter().map(|(_, idx)| idx).collect();
    Some((degree, knots, order))
}

fn eval_bspline_basis_vector(degree: usize, knots: &[f64], n: usize, u: f64) -> Option<Vec<f64>> {
    let n_plus_deg = n.checked_add(degree)?;
    let expected_knots = n_plus_deg.checked_add(1_usize)?;
    if n <= degree || knots.len() != expected_knots {
        return None;
    }
    let dom_lo = knots[degree];
    let dom_hi = knots[n];
    if !u.is_finite() || u < dom_lo || u > dom_hi {
        return None;
    }
    let mut vals = Vec::with_capacity(n_plus_deg);
    for pair in knots.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        let val = if a < b && ((a <= u && u < b) || (u == dom_hi && b == dom_hi)) {
            1.0
        } else {
            0.0
        };
        vals.push(val);
    }
    for k in 1..=degree {
        let len = n_plus_deg.checked_sub(k)?;
        let mut next = Vec::with_capacity(len);
        for j in 0..len {
            let jk = j.checked_add(k)?;
            let j1 = j.checked_add(1_usize)?;
            let jk1 = jk.checked_add(1_usize)?;
            let d1 = knots[jk] - knots[j];
            let d2 = knots[jk1] - knots[j1];
            let mut sum = 0.0;
            if d1 > 0.0 {
                sum += ((u - knots[j]) / d1) * vals[j];
            }
            if d2 > 0.0 {
                sum += ((knots[jk1] - u) / d2) * vals[j1];
            }
            next.push(sum);
        }
        vals = next;
    }
    Some(vals)
}

fn eval_nurbs_curve_local(curve: &NurbsCurve, u: f64) -> Option<[f64; 3]> {
    let degree = usize::try_from(curve.degree()).ok()?;
    let poles = curve.control_points();
    let weights = curve.pole_rows().weights();
    let basis = eval_bspline_basis_vector(degree, curve.knots().as_slice(), poles.len(), u)?;
    let mut numer = [0.0_f64; 3];
    let mut denom = 0.0_f64;
    for (i, (pole, &b)) in poles.iter().zip(&basis).enumerate() {
        if b == 0.0 {
            continue;
        }
        let w = weights.as_ref().map_or(1.0, |ws| ws[i]);
        let coeff = b * w;
        let p = pole.get();
        numer[0] += coeff * p.x;
        numer[1] += coeff * p.y;
        numer[2] += coeff * p.z;
        denom += coeff;
    }
    (denom > 0.0).then_some([numer[0] / denom, numer[1] / denom, numer[2] / denom])
}

fn eval_nurbs_surface_local(surface: &NurbsSurface, u: f64, v: f64) -> Option<[f64; 3]> {
    let u_deg = usize::try_from(surface.u_degree()).ok()?;
    let v_deg = usize::try_from(surface.v_degree()).ok()?;
    let rows = surface.pole_grid().points();
    let u_count = rows.len();
    let v_count = rows.first()?.len();
    let bu = eval_bspline_basis_vector(u_deg, surface.u_knots().as_slice(), u_count, u)?;
    let bv = eval_bspline_basis_vector(v_deg, surface.v_knots().as_slice(), v_count, v)?;
    let weights = surface.weights();
    let mut numer = [0.0_f64; 3];
    let mut denom = 0.0_f64;
    for (iu, row) in rows.iter().enumerate() {
        if bu[iu] == 0.0 {
            continue;
        }
        for (iv, pole) in row.iter().enumerate() {
            if bv[iv] == 0.0 {
                continue;
            }
            let w = weights.as_ref().map_or(1.0, |ws| ws[iu][iv].get());
            let coeff = bu[iu] * bv[iv] * w;
            let p = pole.get();
            numer[0] += coeff * p.x;
            numer[1] += coeff * p.y;
            numer[2] += coeff * p.z;
            denom += coeff;
        }
    }
    (denom > 0.0).then_some([numer[0] / denom, numer[1] / denom, numer[2] / denom])
}
