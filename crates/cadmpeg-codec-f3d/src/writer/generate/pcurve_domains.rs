// SPDX-License-Identifier: Apache-2.0
//! The parameter interval on which each pcurve is written.
//!
//! An ASM pcurve and the curve of its edge share one parameter. A pcurve that
//! runs against the direction of the edge has the negated parameter. The pcurve
//! of a tolerant coedge has the parameter that the coedge states instead,
//! negated when the pcurve is reversed. A use that states no direction, or one
//! that its geometry contradicts, takes the direction of the geometry.

use std::collections::HashMap;

use cadmpeg_asm::brep::records::TolerantCoedgeParameters;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv, surface_point};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveNurbs};
use cadmpeg_ir::geometry::{CurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::topology::{Coedge, PcurveUse, Sense};
use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;

use super::pcurve_supports::PcurveSupports;
use crate::writer::primitives::native_edge_range;

const DOMAIN_ROUNDING: f64 = 1e-9;
const INTERIOR_SAMPLES: u8 = 5;

fn ends_agree(left: [f64; 2], right: [f64; 2]) -> bool {
    let tolerance = DOMAIN_ROUNDING * (1.0 + right[0].abs().max(right[1].abs()));
    (left[0] - right[0]).abs() <= tolerance && (left[1] - right[1]).abs() <= tolerance
}

fn increasing([first, last]: [f64; 2]) -> Option<[f64; 2]> {
    let ordered = if first <= last {
        [first, last]
    } else {
        [last, first]
    };
    (ordered[0] < ordered[1] && ordered.iter().all(|end| end.is_finite())).then_some(ordered)
}

/// The interval that the uses of a pcurve cover, and the interval on which the
/// written pcurve covers the same points.
#[derive(Debug, Clone, Copy)]
pub(super) struct PcurveDomain {
    range: [f64; 2],
    written: [f64; 2],
    descending: Option<bool>,
}

impl PcurveDomain {
    fn unchanged(range: [f64; 2]) -> Self {
        Self {
            range,
            written: range,
            descending: None,
        }
    }

    pub(super) fn range(self) -> [f64; 2] {
        self.range
    }

    /// Whether the uses run from the last parameter of the pcurve to the first.
    /// `None` where neither the document nor the geometry tells.
    pub(super) fn descending(self) -> Option<bool> {
        self.descending
    }

    fn at(self, parameter: f64) -> f64 {
        let [first, last] = self.range;
        let [start, end] = self.written;
        if parameter == first {
            start
        } else if parameter == last {
            end
        } else {
            start + (parameter - first) * ((end - start) / (last - first))
        }
    }

    fn joined(self, other: Self) -> Option<Self> {
        ends_agree(other.range.map(|end| self.at(end)), other.written).then(|| {
            let range = [
                self.range[0].min(other.range[0]),
                self.range[1].max(other.range[1]),
            ];
            Self {
                range,
                written: range.map(|end| {
                    if self.range.contains(&end) {
                        self.at(end)
                    } else {
                        other.at(end)
                    }
                }),
                descending: self.descending.or(other.descending),
            }
        })
    }

    pub(super) fn place(self, pcurve: PcurveNurbs) -> Result<PcurveNurbs, CodecError> {
        if self.range == self.written {
            return Ok(pcurve);
        }
        let knots = pcurve
            .knots()
            .as_slice()
            .iter()
            .map(|knot| self.at(*knot))
            .collect::<Vec<_>>();
        PcurveNurbs::new(
            pcurve.degree(),
            knots,
            pcurve.pole_rows().clone(),
            pcurve.periodic(),
        )
        .map_err(|error| CodecError::NotImplemented(error.to_string()))
    }
}

pub(super) struct PcurveDomains<'a>(HashMap<&'a PcurveId, Result<PcurveDomain, String>>);

impl<'a> PcurveDomains<'a> {
    pub(super) fn new<'n>(
        geometry: &'a Topology,
        supports: &PcurveSupports<'a>,
        tolerant_coedges: impl IntoIterator<Item = &'n TolerantCoedgeParameters>,
    ) -> Self {
        let tolerant = tolerant_coedges
            .into_iter()
            .map(|row| (row.coedge.as_str(), row.parameter_range.get()))
            .collect::<HashMap<_, _>>();
        let records = TopologyRecords::new(geometry);
        let mut domains = HashMap::<_, Result<PcurveDomain, String>>::new();
        for coedge in &geometry.coedges {
            for use_ in &coedge.pcurves {
                let Some(pcurve) = records.pcurves(use_.pcurve.as_str()) else {
                    continue;
                };
                let Some(domain) = use_domain(
                    &records,
                    supports,
                    coedge,
                    tolerant.get(coedge.id.as_str()).copied(),
                    use_,
                    pcurve,
                ) else {
                    continue;
                };
                domains
                    .entry(&pcurve.id)
                    .and_modify(|held| {
                        if let (Ok(first), Ok(next)) = (&*held, &domain) {
                            *held = first.joined(*next).ok_or_else(|| {
                                "its uses give it different parameterizations".to_owned()
                            });
                        } else if domain.is_err() {
                            held.clone_from(&domain);
                        }
                    })
                    .or_insert(domain);
            }
        }
        Self(domains)
    }

    pub(super) fn of(&self, pcurve: &PcurveId) -> Result<PcurveDomain, CodecError> {
        self.0.get(pcurve).map_or_else(
            || Ok(PcurveDomain::unchanged([0.0, 1.0])),
            |domain| domain.clone().map_err(CodecError::NotImplemented),
        )
    }
}

fn use_domain(
    records: &TopologyRecords<'_>,
    supports: &PcurveSupports<'_>,
    coedge: &Coedge,
    stated: Option<[f64; 2]>,
    use_: &PcurveUse,
    pcurve: &Pcurve,
) -> Option<Result<PcurveDomain, String>> {
    let edge = records.edges(coedge.edge.as_str())?;
    let edge_range = edge.param_range().and_then(|range| increasing(range.get()));
    let stated_descending = use_
        .parameter_range
        .map(|range| {
            let [first, last] = range.endpoints();
            last < first
        })
        .or_else(|| pcurve.wrapper_reversed());
    let own_range = pcurve.range_of(use_).map(increasing);
    let Some(edge_range) = edge_range else {
        return Some(Ok(PcurveDomain {
            descending: stated_descending,
            ..PcurveDomain::unchanged(own_range??)
        }));
    };
    let curve = edge
        .curve()
        .and_then(|curve| records.curves(curve.as_str()))
        .map(|curve| &curve.geometry);
    let runs_with_edge = |descending: bool| (coedge.sense == Sense::Reversed) == descending;
    let along = |[start, end]: [f64; 2], unchanged: bool| {
        if unchanged {
            [start, end]
        } else {
            [-end, -start]
        }
    };
    let domain_of = |descending: bool| {
        let range = match own_range {
            Some(range) => range?,
            None => along(edge_range, runs_with_edge(descending)),
        };
        let written = stated.and_then(increasing).map_or_else(
            || {
                along(
                    curve.map_or(edge_range, |curve| native_edge_range(edge_range, curve)),
                    runs_with_edge(descending),
                )
            },
            |stated| along(stated, !descending),
        );
        let written = if ends_agree(range, written) {
            range
        } else {
            written
        };
        Some(PcurveDomain {
            range,
            written,
            descending: Some(descending),
        })
    };
    let first = stated_descending.unwrap_or(coedge.sense == Sense::Reversed);
    let assumed = domain_of(first)?;
    if stated_descending.is_some() && assumed.range == assumed.written {
        return Some(Ok(assumed));
    }
    let allowance = records
        .loops(coedge.owner_loop.as_str())
        .and_then(|owner| records.faces(owner.face.as_str()))
        .and_then(|face| face.tolerance)
        .into_iter()
        .chain(edge.tolerance)
        .map(cadmpeg_ir::scalar::PositiveLength::get)
        .fold(COINCIDENCE_TOLERANCE, f64::max);
    let miss = |descending: bool, range: [f64; 2]| {
        let (curve, surface) = curve.zip(supports.geometry(&pcurve.id).ok())?;
        largest_miss(pcurve, surface, curve, |share| {
            let at = |[first, last]: [f64; 2], share: f64| first + share * (last - first);
            let on_edge = if runs_with_edge(descending) {
                share
            } else {
                1.0 - share
            };
            [at(range, share), at(edge_range, on_edge)]
        })
    };
    let fits = |descending: bool| -> Option<(PcurveDomain, bool)> {
        let domain = domain_of(descending)?;
        Some((domain, miss(descending, domain.range)? <= allowance))
    };
    Some(match (fits(first), fits(!first)) {
        (Some((domain, true)), _) | (_, Some((domain, true))) => Ok(domain),
        (Some(_), _) => {
            Err("its parameter is not proportional to the parameter of its edge".to_owned())
        }
        (None, _) => Ok(PcurveDomain {
            descending: stated_descending,
            ..assumed
        }),
    })
}

fn largest_miss(
    pcurve: &Pcurve,
    surface: &SurfaceGeometry,
    curve: &CurveGeometry,
    parameters: impl Fn(f64) -> [f64; 2],
) -> Option<f64> {
    let (SurfaceGeometry::Solved(surface), curve) = (surface, curve.solved()?) else {
        return None;
    };
    let admission = EvaluationAdmission::Standard;
    (1..=INTERIOR_SAMPLES).try_fold(0.0_f64, |largest, sample| {
        let share = f64::from(sample) / f64::from(INTERIOR_SAMPLES + 1);
        let [on_pcurve, on_edge] = parameters(share);
        let uv = pcurve_uv(admission, &pcurve.geometry, on_pcurve)
            .ok()?
            .get();
        let image = surface_point(admission, surface, uv.u, uv.v).ok()?.get();
        let point = curve_point(admission, curve, on_edge).ok()?.get();
        Some(largest.max(image.distance(point)))
    })
}
