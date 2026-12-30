// SPDX-License-Identifier: Apache-2.0
//! The association of the two pcurves of a seam with the two uses of its edge
//! in one loop.
//!
//! The two pcurves are images of one curve on opposite sides of a face in
//! parameter space. The part of the loop between the two uses runs from one
//! image to the other, so its displacement in parameter space states which
//! image each use has.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::model_curve_point_by_id;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::ids::{CurveId, PcurveId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;

use crate::ids::{self, kind};
use crate::parse::Exchange;

use super::{
    curve_carrier_record, directed_curve_range, index_fraction, mapped_pcurve_closest,
    pcurve_endpoint_fit, pcurve_selection_uv, surface_selection_point, CarrierIndex, EdgeDef,
    PcurveSeedCache, PcurveSelectionFailure, VertexDef,
};

const FOLLOW_STEPS: usize = 16;

const DISPLACEMENT_ALLOWANCE: f64 = 0.25;

pub(super) struct LoopUse<'a> {
    pub(super) edge_step: u64,
    pub(super) edge: &'a EdgeDef,
    pub(super) forward: bool,
    pub(super) pcurves: Vec<PcurveId>,
}

impl LoopUse<'_> {
    fn vertices(&self) -> (u64, u64) {
        let (start, end) = self.edge.vertices();
        if self.forward {
            (start, end)
        } else {
            (end, start)
        }
    }
}

#[derive(Clone, Copy)]
struct Image {
    start: Point2,
    end: Point2,
}

pub(super) struct SeamReader<'a, 'i, 'c> {
    pub(super) index: &'a ModelIndex<'i>,
    pub(super) exchange: &'a Exchange,
    pub(super) surface: &'a Surface,
    pub(super) vdefs: &'a BTreeMap<u64, VertexDef>,
    pub(super) point_positions: &'a CarrierIndex,
    pub(super) seed_cache: &'a std::cell::RefCell<PcurveSeedCache>,
    pub(super) ctx: &'a DecodeContext<'c>,
}

impl SeamReader<'_, '_, '_> {
    pub(super) fn associate(
        &self,
        uses: &[LoopUse<'_>],
    ) -> Result<BTreeMap<usize, PcurveId>, CodecError> {
        let mut pairs = BTreeMap::<u64, Vec<usize>>::new();
        for (position, edge_use) in uses.iter().enumerate() {
            if edge_use.pcurves.len() == 2 {
                pairs.entry(edge_use.edge_step).or_default().push(position);
            }
        }
        let mut associated = BTreeMap::new();
        for positions in pairs.into_values() {
            let [first, second] = positions[..] else {
                continue;
            };
            if uses[first].forward == uses[second].forward {
                continue;
            }
            let [one, other] = &uses[first].pcurves[..] else {
                continue;
            };
            match self.first_has_one(uses, [first, second], [one, other])? {
                Some(true) => {
                    associated.insert(first, one.clone());
                    associated.insert(second, other.clone());
                }
                Some(false) => {
                    associated.insert(first, other.clone());
                    associated.insert(second, one.clone());
                }
                None => {}
            }
        }
        Ok(associated)
    }

    fn first_has_one(
        &self,
        uses: &[LoopUse<'_>],
        [first, second]: [usize; 2],
        [one, other]: [&PcurveId; 2],
    ) -> Result<Option<bool>, CodecError> {
        let edge_use = &uses[first];
        let (Some(one), Some(other)) = (self.image(edge_use, one)?, self.image(edge_use, other)?)
        else {
            return Ok(None);
        };
        let between = displacement(one.end, other.end);
        let onward = self.turns(uses, [first, second], one.end, between)?;
        let back = self.turns(uses, [second, first], one.start, between)?;
        Ok(match (onward, back.and_then(i8::checked_neg)) {
            (Some(onward), Some(back)) if onward != back => None,
            (Some(1), _) | (None, Some(1)) => Some(true),
            (Some(-1), _) | (None, Some(-1)) => Some(false),
            _ => None,
        })
    }

    fn turns(
        &self,
        uses: &[LoopUse<'_>],
        [from, to]: [usize; 2],
        mut joint: Point2,
        between: Point2,
    ) -> Result<Option<i8>, CodecError> {
        let square = between.u.mul_add(between.u, between.v * between.v);
        let mut turns = 0.0;
        let mut position = from;
        loop {
            let Some(next) = position
                .checked_add(1)
                .and_then(|n| n.checked_rem(uses.len()))
            else {
                return Ok(None);
            };
            let (_, vertex) = uses[position].vertices();
            if uses[next].vertices().0 != vertex || !self.separates(vertex, joint, between)? {
                return Ok(None);
            }
            position = next;
            if position == to {
                break;
            }
            let mut along = None;
            for pcurve in &uses[position].pcurves {
                let Some(image) = self.image(&uses[position], pcurve)? else {
                    return Ok(None);
                };
                let step = displacement(image.start, image.end);
                let step = step.u.mul_add(between.u, step.v * between.v) / square;
                if along.is_some_and(|along: f64| (along - step).abs() > DISPLACEMENT_ALLOWANCE) {
                    return Ok(None);
                }
                along = Some(step);
                joint = image.end;
            }
            let Some(along) = along else {
                return Ok(None);
            };
            turns += along;
        }
        Ok([-1_i8, 0, 1]
            .into_iter()
            .find(|&whole| (turns - f64::from(whole)).abs() <= DISPLACEMENT_ALLOWANCE))
    }

    fn separates(&self, vertex: u64, joint: Point2, between: Point2) -> Result<bool, CodecError> {
        let Some(point) = self.vertex_point(vertex) else {
            return Ok(false);
        };
        // Two fractions, so that a whole number of periods is not taken for a
        // point that stays.
        for fraction in [1.0 / 2.0, 1.0 / 3.0] {
            let Some(passed) = surface_selection_point(
                self.ctx,
                self.index,
                &self.surface.id,
                between.u.mul_add(fraction, joint.u),
                between.v.mul_add(fraction, joint.v),
            )?
            else {
                return Ok(false);
            };
            if passed.distance(point) > self.bound() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn vertex_point(&self, vertex: u64) -> Option<Point3> {
        self.point_positions
            .get(self.vdefs.get(&vertex)?.point)
            .copied()
    }

    fn bound(&self) -> f64 {
        COINCIDENCE_TOLERANCE.max(self.index.ir().tolerances.linear.get())
    }

    fn image(
        &self,
        edge_use: &LoopUse<'_>,
        pcurve: &PcurveId,
    ) -> Result<Option<Image>, CodecError> {
        let (start, end) = edge_use.edge.curve_vertices();
        let (Some(first), Some(last), Some(pcurve), Some(curve)) = (
            self.vertex_point(start),
            self.vertex_point(end),
            self.index
                .pcurves(pcurve.as_str(), cadmpeg_ir::index::StandardIndex),
            edge_use
                .edge
                .curve()
                .and_then(|curve| curve_carrier_record(curve, self.exchange)),
        ) else {
            return Ok(None);
        };
        let curve = CurveId::from(ids::data(kind!("curve"), curve));
        let ends = [first, last].map(|point| (point, self.bound()));
        let Some([from, to]) =
            directed_curve_range(self.ctx, self.index, &curve, ends, start == end)?
        else {
            return Ok(None);
        };
        let mut points = vec![first];
        for step in 1..=FOLLOW_STEPS {
            let fraction = index_fraction(step, FOLLOW_STEPS);
            let Some(point) = finite_or_refusal(model_curve_point_by_id(
                EvaluationAdmission::Decode(self.ctx),
                self.index,
                &curve,
                from.mul_add(1.0 - fraction, to * fraction),
            ))?
            else {
                return Ok(None);
            };
            points.push(point.get());
        }
        let fit = match pcurve_endpoint_fit(
            self.index,
            pcurve,
            self.surface,
            first,
            last,
            self.seed_cache,
            self.ctx,
        ) {
            Ok(Some(fit)) => fit,
            Err(PcurveSelectionFailure::ResourceLimit(limit)) => {
                return Err(CodecError::ResourceLimit(limit));
            }
            Err(PcurveSelectionFailure::Resource(error)) => return Err(error),
            Ok(None) | Err(_) => return Ok(None),
        };
        // Both ends of a domain that closes have the point of the start.
        let domain = pcurve.geometry.parameter_domain(self.ctx)?;
        let starts = std::iter::once(fit.start_parameter).chain(
            domain
                .map(IncreasingParameterInterval::endpoints)
                .into_iter()
                .flatten(),
        );
        for start in starts {
            let Some(range) = self.follow(pcurve, start, &points)? else {
                continue;
            };
            let [Some(start), Some(end)] = [
                pcurve_selection_uv(self.ctx, &pcurve.geometry, range[0])?,
                pcurve_selection_uv(self.ctx, &pcurve.geometry, range[1])?,
            ] else {
                return Ok(None);
            };
            let image = Image { start, end };
            return Ok(Some(if edge_use.forward == edge_use.edge.same() {
                image
            } else {
                Image {
                    start: image.end,
                    end: image.start,
                }
            }));
        }
        Ok(None)
    }

    fn follow(
        &self,
        pcurve: &cadmpeg_ir::geometry::pcurve::Pcurve,
        start: f64,
        points: &[Point3],
    ) -> Result<Option<[f64; 2]>, CodecError> {
        let mut first = None;
        let mut parameter = start;
        let mut step = 0.0;
        for &point in points {
            let Some((miss, foot)) = mapped_pcurve_closest(
                self.ctx,
                self.index,
                &self.surface.id,
                &pcurve.geometry,
                point,
                parameter + step,
                0.0,
            )?
            else {
                return Ok(None);
            };
            // Written so that a distance that is not a number is no foot.
            let met = miss <= self.bound();
            if !met || (foot - parameter) * step < 0.0 {
                return Ok(None);
            }
            if first.is_some() {
                step = foot - parameter;
            }
            first.get_or_insert(foot);
            parameter = foot;
        }
        Ok(first.map(|first| [first, parameter]))
    }
}

fn displacement(from: Point2, to: Point2) -> Point2 {
    Point2::new(to.u - from.u, to.v - from.v)
}

#[cfg(test)]
mod tests;
