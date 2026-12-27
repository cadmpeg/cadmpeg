// SPDX-License-Identifier: Apache-2.0
//! A face's area under its region rule, and the two readings of a face whose
//! region rests on its declared orientation.
//!
//! The declared reading is the region on the left of the oriented loops; the
//! complement is the rest of the domain. When one reading has zero area
//! within its error, the other is the face's region whatever the
//! orientation: the empty-reading witness confirms the declared reading or
//! puts the face in conflict. Otherwise the area is measured under the
//! declared reading with the complement as a candidate.

use crate::area::{domain_area_with_bases, region_area_with_bases, Area};
use crate::boundary::ResolvedLoop;
use crate::canonical::surface::{Chart, FaceSpanBases};
use crate::context::Eval;
use crate::failure::Measure;
use crate::reason::UnavailableReason;
use crate::region::{LoopShape, Region};
use crate::report::RegionRule;
use crate::value::{
    measured, BoxValue, Errors, Measured, Method, Quantity, Range, Reading, Scalar, Sweep,
    Unavailable, Unit,
};

pub(super) struct AreaInput<'a, 'b, 'ir> {
    pub(super) id: &'a str,
    pub(super) chart: &'a Chart<'ir>,
    pub(super) region: &'a Region,
    pub(super) shapes: &'a [Option<LoopShape>],
    pub(super) resolved: &'a [Option<&'b ResolvedLoop<'ir>>],
    pub(super) scale: f64,
    pub(super) boundary_model: f64,
    pub(super) placement: &'a dyn Fn(f64) -> f64,
    pub(super) span_bases: Option<&'a FaceSpanBases>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Settled,
    Confirmed,
    Conflict,
    Unconfirmed,
    Contradicted,
}

pub(crate) trait Coordinates {
    fn coordinates(&self) -> Vec<f64>;
}

impl Coordinates for Scalar {
    fn coordinates(&self) -> Vec<f64> {
        vec![self.value.get()]
    }
}

impl Coordinates for Range {
    fn coordinates(&self) -> Vec<f64> {
        vec![self.min.get(), self.max.get()]
    }
}

impl Coordinates for Sweep {
    fn coordinates(&self) -> Vec<f64> {
        let mut coordinates = vec![self.value.get(), if self.full { 1.0 } else { 0.0 }];
        coordinates.extend(
            self.intervals
                .iter()
                .flat_map(|[start, end]| [start.get(), end.get()]),
        );
        coordinates
    }
}

impl Coordinates for BoxValue {
    fn coordinates(&self) -> Vec<f64> {
        let (low, high) = (self.min.get(), self.max.get());
        vec![low.x, low.y, low.z, high.x, high.y, high.z]
    }
}

fn same<T: Coordinates>(a: &Measured<T>, b: &Measured<T>) -> bool {
    let allowed = a.numeric_error().get()
        + b.numeric_error().get()
        + a.model_uncertainty().get()
        + b.model_uncertainty().get();
    let (first, second) = (a.value().coordinates(), b.value().coordinates());
    first.len() == second.len()
        && first
            .iter()
            .zip(second)
            .all(|(x, y)| (x - y).abs() <= allowed)
}

#[derive(Debug, Clone)]
pub(crate) struct Readings<T> {
    pub(crate) declared: Quantity<T>,
    pub(crate) complement: Option<Quantity<T>>,
}

impl<T: Clone + Coordinates> Readings<T> {
    pub(crate) const fn single(value: Quantity<T>) -> Self {
        Self {
            declared: value,
            complement: None,
        }
    }

    pub(crate) fn reported(&self, verdict: Verdict, entity: &str) -> Quantity<T> {
        let Some(complement) = &self.complement else {
            return self.declared.clone();
        };
        match verdict {
            Verdict::Settled | Verdict::Confirmed => self.declared.clone(),
            Verdict::Conflict => complement.clone(),
            Verdict::Unconfirmed => match (&self.declared, complement) {
                (Quantity::Measured(declared), Quantity::Measured(complement))
                    if same(declared, complement) =>
                {
                    self.declared.clone()
                }
                (Quantity::Measured(declared), Quantity::Measured(complement)) => {
                    Quantity::Measured(declared.clone().under_reading(
                        Reading::Declared,
                        vec![complement.clone().into_candidate(Reading::Complement)],
                    ))
                }
                (Quantity::Measured(declared), Quantity::Unavailable(_)) => Quantity::Measured(
                    declared
                        .clone()
                        .under_reading(Reading::Declared, Vec::new()),
                ),
                (Quantity::Unavailable(_), _) => self.declared.clone(),
            },
            Verdict::Contradicted => match (&self.declared, complement) {
                (Quantity::Measured(declared), Quantity::Measured(complement))
                    if !same(declared, complement) =>
                {
                    Quantity::Unavailable(
                        Unavailable::new(
                            UnavailableReason::RegionOrientationConflict,
                            Some(entity),
                            "a witness contradicts the face's declared orientation",
                        )
                        .with_candidates(vec![
                            declared.clone().into_candidate(Reading::Declared),
                            complement.clone().into_candidate(Reading::Complement),
                        ]),
                    )
                }
                (Quantity::Measured(declared), Quantity::Unavailable(_)) => Quantity::Unavailable(
                    Unavailable::new(
                        UnavailableReason::RegionOrientationConflict,
                        Some(entity),
                        "a witness contradicts the face's declared orientation",
                    )
                    .with_candidates(vec![declared.clone().into_candidate(Reading::Declared)]),
                ),
                _ => self.declared.clone(),
            },
        }
    }
}

pub(super) struct FaceArea {
    pub(super) area: Readings<Scalar>,
    pub(super) verdict: Verdict,
}

impl AreaInput<'_, '_, '_> {
    fn quantity(&self, area: Area) -> Quantity<Scalar> {
        let method =
            if self.region.rule == RegionRule::WholeSurface && self.chart.closed_area().is_some() {
                Method::ClosedForm
            } else {
                Method::BoundaryQuadrature
            };
        measured(
            Scalar::new(area.value),
            Unit::SquareMillimeter,
            method,
            Errors::new(
                area.numeric_error,
                self.boundary_model + (self.placement)(area.value),
            ),
            self.id,
        )
    }

    fn empty(&self, area: Area) -> bool {
        area.value.abs() <= area.numeric_error + self.boundary_model
    }
}

pub(super) fn face_area(eval: &Eval<'_, '_>, input: &AreaInput<'_, '_, '_>) -> Measure<FaceArea> {
    let declared = region_area_with_bases(
        eval,
        input.chart,
        input.region,
        input.shapes,
        input.resolved,
        input.scale,
        input.span_bases,
    )?;
    if input.region.rule != RegionRule::DeclaredOrientation {
        return Ok(FaceArea {
            area: Readings::single(input.quantity(declared)),
            verdict: Verdict::Settled,
        });
    }
    let domain = domain_area_with_bases(eval, input.chart, input.scale, input.span_bases)?;
    let complement = Area {
        value: domain.value - declared.value,
        numeric_error: domain.numeric_error + declared.numeric_error,
    };
    let (declared_empty, complement_empty) = (input.empty(declared), input.empty(complement));
    let verdict = if complement_empty && !declared_empty {
        Verdict::Confirmed
    } else if declared_empty && !complement_empty {
        Verdict::Conflict
    } else {
        Verdict::Unconfirmed
    };
    Ok(FaceArea {
        area: Readings {
            declared: input.quantity(declared),
            complement: Some(input.quantity(complement)),
        },
        verdict,
    })
}

#[cfg(test)]
mod tests {
    use super::{Readings, Verdict};
    use crate::reason::UnavailableReason;
    use crate::value::{measured, Errors, Method, Quantity, Scalar, Unavailable, Unit};

    #[test]
    fn a_contradicted_face_without_a_complement_reports_the_conflict() {
        let declared = measured(
            Scalar::new(10.0),
            Unit::SquareMillimeter,
            Method::ClosedForm,
            Errors::new(0.0, 0.0),
            "f1",
        );
        let complement = Quantity::Unavailable(Unavailable::new(
            UnavailableReason::QuadratureNotConverged,
            Some("f1"),
            "missing complement",
        ));
        let readings = Readings {
            declared,
            complement: Some(complement),
        };
        let reported = readings.reported(Verdict::Contradicted, "f1");
        assert!(
            matches!(
                reported,
                Quantity::Unavailable(ref unavailable)
                    if unavailable.reason() == UnavailableReason::RegionOrientationConflict
            ),
            "got {reported:?}"
        );
    }
}
