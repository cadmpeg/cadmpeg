// SPDX-License-Identifier: Apache-2.0
//! The parameter interval on which each pcurve is written.
//!
//! An ASM pcurve and the curve of its edge share one parameter. A pcurve that
//! runs against the direction of the edge has the negated parameter. The pcurve
//! of a tolerant coedge has the parameter that the coedge states instead,
//! negated when the pcurve is reversed. A use that states no direction, or one
//! that its geometry contradicts, takes the direction of the geometry. A pcurve
//! that lies on its edge at another rate is fitted again at the parameter of the
//! edge.

use std::collections::HashMap;
use std::sync::Arc;

use cadmpeg_asm::brep::records::TolerantCoedgeParameters;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv, surface_point};
use cadmpeg_ir::eval::{
    curve_derivative, pcurve_point_and_tangent, surface_partials, CurveDerivative,
};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{Coedge, PcurveUse, Sense};
use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;

use super::pcurve_supports::PcurveSupports;
use crate::writer::primitives::native_edge_range;

const DOMAIN_ROUNDING: f64 = 1e-9;
const INTERIOR_SAMPLES: u8 = 5;
/// The numbers of cubic spans that a fit at the parameter of the edge tries.
const FIT_SPANS: [u8; 5] = [4, 8, 16, 32, 64];
/// The part of the tolerance that ends the search for a nearer fit.
const FIT_SHARE: f64 = 0.1;
const FOOT_STEPS: usize = 8;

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
#[derive(Debug, Clone)]
pub(super) struct PcurveDomain {
    range: [f64; 2],
    written: [f64; 2],
    descending: Option<bool>,
    /// The pcurve at the parameter of its edge, where the stored one has another.
    fitted: Option<Arc<PcurveGeometry>>,
}

impl PcurveDomain {
    fn unchanged(range: [f64; 2]) -> Self {
        Self {
            range,
            written: range,
            descending: None,
            fitted: None,
        }
    }

    pub(super) fn range(&self) -> [f64; 2] {
        self.range
    }

    /// Whether the uses run from the last parameter of the pcurve to the first.
    /// `None` where neither the document nor the geometry tells.
    pub(super) fn descending(&self) -> Option<bool> {
        self.descending
    }

    /// The geometry to write for `stored`.
    pub(super) fn geometry<'a>(&'a self, stored: &'a PcurveGeometry) -> &'a PcurveGeometry {
        self.fitted.as_deref().unwrap_or(stored)
    }

    fn at(&self, parameter: f64) -> f64 {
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

    fn joined(&self, other: &Self) -> Option<Self> {
        if self.fitted != other.fitted {
            return None;
        }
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
                fitted: self.fitted.clone(),
            }
        })
    }

    pub(super) fn place(&self, pcurve: PcurveNurbs) -> Result<PcurveNurbs, CodecError> {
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
                            *held = first.joined(next).ok_or_else(|| {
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
            fitted: None,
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
    let carriers = curve
        .zip(supports.geometry(&pcurve.id).ok())
        .and_then(|(curve, surface)| match surface {
            SurfaceGeometry::Solved(surface) => Some((surface, curve.solved()?)),
            SurfaceGeometry::Procedural { .. } => None,
        });
    let along_edge = |descending: bool| {
        let [start, end] = edge_range;
        if runs_with_edge(descending) {
            [start, end]
        } else {
            [end, start]
        }
    };
    let fits = |descending: bool| -> Option<(PcurveDomain, bool)> {
        let domain = domain_of(descending)?;
        let (surface, curve) = carriers?;
        let on_edge = along_edge(descending);
        let miss = largest_miss(&pcurve.geometry, surface, curve, domain.range, on_edge)?;
        Some((domain, miss <= allowance))
    };
    Some(match (fits(first), fits(!first)) {
        (Some((domain, true)), _) | (_, Some((domain, true))) => Ok(domain),
        (Some((domain, _)), other) => [
            Some((first, domain)),
            other.map(|(domain, _)| (!first, domain)),
        ]
        .into_iter()
        .flatten()
        .find_map(|(descending, domain)| {
            let (surface, curve) = carriers?;
            fitted_to_edge(
                &pcurve.geometry,
                surface,
                curve,
                &domain,
                along_edge(descending),
                allowance,
            )
        })
        .ok_or_else(|| "it does not lie on its edge".to_owned()),
        (None, _) => Ok(PcurveDomain {
            descending: stated_descending,
            ..assumed
        }),
    })
}

fn between([first, last]: [f64; 2], share: f64) -> f64 {
    first + share * (last - first)
}

/// The shares of `on_edge` at which a pcurve is compared with its edge. An edge
/// of chords is compared at the points that it states: source files give both
/// curves of an intersection there, and between them only the pcurve follows the
/// surface.
fn compared_shares(curve: &SolvedCurveGeometry, on_edge: [f64; 2]) -> Vec<f64> {
    let stated = match curve {
        SolvedCurveGeometry::Nurbs(nurbs) if nurbs.degree() == 1 => nurbs.knots().to_vec(),
        SolvedCurveGeometry::Polyline(polyline) => polyline
            .parameters()
            .into_iter()
            .flatten()
            .map(FiniteReal::get)
            .collect(),
        _ => Vec::new(),
    };
    let shares = stated
        .into_iter()
        .map(|at| (at - on_edge[0]) / (on_edge[1] - on_edge[0]))
        .filter(|share| 0.0 < *share && *share < 1.0)
        .collect::<Vec<_>>();
    if shares.is_empty() {
        (1..=INTERIOR_SAMPLES)
            .map(|sample| f64::from(sample) / f64::from(INTERIOR_SAMPLES + 1))
            .collect()
    } else {
        shares
    }
}

/// The largest distance between the image of the pcurve on `range` and the
/// curve on `on_edge`, compared at equal shares of the two intervals.
fn largest_miss(
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    curve: &SolvedCurveGeometry,
    range: [f64; 2],
    on_edge: [f64; 2],
) -> Option<f64> {
    compared_shares(curve, on_edge)
        .into_iter()
        .try_fold(0.0_f64, |largest, share| {
            miss_at(
                pcurve,
                surface,
                curve,
                between(range, share),
                between(on_edge, share),
            )
            .map(|miss| largest.max(miss))
        })
}

fn miss_at(
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    curve: &SolvedCurveGeometry,
    on_pcurve: f64,
    on_edge: f64,
) -> Option<f64> {
    let admission = EvaluationAdmission::Standard;
    let uv = pcurve_uv(admission, pcurve, on_pcurve).ok()?.get();
    let image = surface_point(admission, surface, uv.u, uv.v).ok()?.get();
    let point = curve_point(admission, curve, on_edge).ok()?.get();
    Some(image.distance(point))
}

/// The pcurve as a cubic spline at the parameter of its edge: `domain.written`
/// runs with `on_edge`. `None` where the pcurve leaves the curve of the edge.
fn fitted_to_edge(
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    curve: &SolvedCurveGeometry,
    domain: &PcurveDomain,
    on_edge: [f64; 2],
    tolerance: f64,
) -> Option<PcurveDomain> {
    let written = domain.written;
    let rate = (on_edge[1] - on_edge[0]) / (written[1] - written[0]);
    let mut nearest: Option<(f64, PcurveGeometry)> = None;
    for spans in FIT_SPANS {
        let share = |node: u8| f64::from(node) / f64::from(spans);
        let nodes = (0..=spans)
            .map(|node| {
                let at_edge = between(on_edge, share(node));
                let (uv, slope) = foot(pcurve, surface, curve, domain.range, share(node), at_edge)?;
                Some((
                    between(written, share(node)),
                    uv,
                    slope.map(|part| part * rate),
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        let fitted = PcurveGeometry::Nurbs {
            nurbs: cubic_through(&nodes)?,
        };
        let worst = (1..u16::from(spans) * 4).try_fold(0.0_f64, |worst, part| {
            let share = f64::from(part) / f64::from(u16::from(spans) * 4);
            let on_pcurve = between(written, share);
            miss_at(&fitted, surface, curve, on_pcurve, between(on_edge, share))
                .map(|miss| worst.max(miss))
        })?;
        if nearest.as_ref().is_none_or(|(held, _)| worst < *held) {
            nearest = Some((worst, fitted));
        }
        if worst <= tolerance * FIT_SHARE {
            break;
        }
    }
    let (worst, fitted) = nearest?;
    (worst <= tolerance).then(|| PcurveDomain {
        range: written,
        written,
        descending: domain.descending,
        fitted: Some(Arc::new(fitted)),
    })
}

/// The point of the pcurve that lies nearest to the curve at `at_edge`, and the
/// rate at which it moves there with the parameter of the edge. The ends of the
/// pcurve stay.
fn foot(
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    curve: &SolvedCurveGeometry,
    range: [f64; 2],
    share: f64,
    at_edge: f64,
) -> Option<([f64; 2], [f64; 2])> {
    let admission = EvaluationAdmission::Standard;
    let target = curve_point(admission, curve, at_edge).ok()?.get();
    let speed = curve_derivative(admission, curve, at_edge, CurveDerivative::First)
        .ok()?
        .get();
    let mut parameter = between(range, share);
    let steps = if share == 0.0 || share == 1.0 {
        0
    } else {
        FOOT_STEPS
    };
    for step in 0..=steps {
        let held = pcurve_point_and_tangent(admission, pcurve, parameter);
        let (uv, tangent) = (held.point.ok()?.get(), held.tangent.ok()?.get());
        let partials = surface_partials(admission, surface, uv.u, uv.v)
            .ok()?
            .into_raw();
        let (along_u, along_v) = (partials.du, partials.dv);
        if step < steps {
            let moves = along_u.scale(tangent.u) + along_v.scale(tangent.v);
            let gap = target.vector_from(partials.point);
            let next = parameter + gap.dot(moves) / moves.dot(moves);
            if !next.is_finite() {
                return None;
            }
            parameter = next.clamp(range[0], range[1]);
            continue;
        }
        let [uu, mixed, vv] = [
            along_u.dot(along_u),
            along_u.dot(along_v),
            along_v.dot(along_v),
        ];
        let [on_u, on_v] = [along_u.dot(speed), along_v.dot(speed)];
        let area = uu * vv - mixed * mixed;
        let slope = [
            (on_u * vv - on_v * mixed) / area,
            (on_v * uu - on_u * mixed) / area,
        ];
        return (slope.iter().all(|part| part.is_finite())).then_some(([uv.u, uv.v], slope));
    }
    None
}

/// The cubic spline that takes each value and slope at its parameter.
fn cubic_through(nodes: &[(f64, [f64; 2], [f64; 2])]) -> Option<PcurveNurbs> {
    let (first, last) = (nodes.first()?, nodes.last()?);
    let mut knots = vec![first.0; 4];
    let mut points = vec![Point2::new(first.1[0], first.1[1])];
    for pair in nodes.windows(2) {
        let ((start, from, leaving), (end, to, arriving)) = (pair[0], pair[1]);
        let third = (end - start) / 3.0;
        let moved = |at: [f64; 2], slope: [f64; 2], by: f64| {
            Point2::new(at[0] + slope[0] * by, at[1] + slope[1] * by)
        };
        points.push(moved(from, leaving, third));
        points.push(moved(to, arriving, -third));
        points.push(Point2::new(to[0], to[1]));
        knots.extend([end; 3]);
    }
    knots.push(last.0);
    PcurveNurbs::new(3, knots, PcurveNurbsPoles::Polynomial { points }, false).ok()
}
