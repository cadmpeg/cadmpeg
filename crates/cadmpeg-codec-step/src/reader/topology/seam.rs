// SPDX-License-Identifier: Apache-2.0
//! The association of the two pcurves of a seam with the two uses of its edge
//! in one loop.
//!
//! The two pcurves are images of one curve on opposite sides of a face in
//! parameter space. The part of the loop between the two uses runs from one
//! image to the other, so its displacement in parameter space states which
//! image each use has.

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
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;

use crate::ids::{self, kind};
use crate::parse::Exchange;

use super::{
    curve_carrier_record, directed_curve_range, index_fraction, mapped_pcurve_closest,
    pcurve_endpoint_fit, pcurve_selection_uv, surface_selection_point, CarrierIndex, EdgeDef,
    PcurveSeedCache, PcurveSelectionFailure, VertexDef,
};

/// The steps in which an edge is followed along a pcurve. A step of a full
/// turn is an arc short enough for the search from the previous foot.
const FOLLOW_STEPS: usize = 16;

/// The largest difference, in distances between the two images, from the whole
/// number of such distances that the displacement between two images is.
const DISPLACEMENT_ALLOWANCE: f64 = 0.25;

/// One use of an edge, in the order of its loop.
pub(super) struct LoopUse<'a> {
    pub(super) edge_step: u64,
    pub(super) edge: &'a EdgeDef,
    /// The loop runs from the start vertex of the edge to its end vertex.
    pub(super) forward: bool,
    /// The pcurves of the edge curve on the surface of the face.
    pub(super) pcurves: Vec<PcurveId>,
}

impl LoopUse<'_> {
    /// The vertices of the use in the direction of the loop.
    fn vertices(&self) -> (u64, u64) {
        let (start, end) = self.edge.vertices();
        if self.forward {
            (start, end)
        } else {
            (end, start)
        }
    }
}

/// The ends of one use in parameter space, in the direction of the loop.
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
    /// The pcurve of each use, by its position in `uses`, of an edge that the
    /// loop uses once in each direction and that has two pcurves on the
    /// surface. An edge whose loop does not tell the two apart has none.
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

    /// Whether the use at `first` has the image `one` and the use at `second`
    /// the image `other`. `None` where the loop states neither this nor the
    /// opposite.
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
        // The loop leaves the first use at its end and returns to its start.
        let onward = self.turns(uses, [first, second], one.end, between)?;
        let back = self.turns(uses, [second, first], one.start, between)?;
        Ok(match (onward, back.map(|turns| -turns)) {
            (Some(onward), Some(back)) if onward != back => None,
            (Some(1), _) | (None, Some(1)) => Some(true),
            (Some(-1), _) | (None, Some(-1)) => Some(false),
            _ => None,
        })
    }

    /// The displacement of the loop from the end of the use at `from` to the
    /// start of the use at `to`, as a whole number of the displacement
    /// `between` the two images. `None` where a use on the way has no image,
    /// where two uses do not meet at a vertex, or where a joint is a point of
    /// the surface for more than one parameter pair between the images, such as
    /// a pole, which states no displacement.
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
            let next = (position + 1) % uses.len();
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

    /// Whether the surface leaves the point of `vertex`, which it has at
    /// `joint`, on the way along `between`.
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

    /// The image of `edge_use` that `pcurve` gives. The edge is followed along
    /// its curve, so that an edge that closes has the displacement of its turn.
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

    /// The parameters of `pcurve` at the first and the last of `points`, met in
    /// their order from `start` without a turn.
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
                // A step of a small arc is within the coincidence tolerance.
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
