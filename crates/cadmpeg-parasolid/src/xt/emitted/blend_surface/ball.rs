// SPDX-License-Identifier: Apache-2.0
//! The rolling ball of a constant-radius blend as a support of a
//! surface-intersection chart: the pipe surface its spheres sweep along the
//! exact centre locus, and the contact track it leaves on each support.
//!
//! The stored spine is a chart of the centre locus, so each centre moves
//! from the stored spine point to the point at the radius from both supports
//! ([`Solver::solve_ball`]). A point's nearest centre is found by Newton steps
//! on `c'(s)·(p − c(s))` along the exact locus, seeded where the point
//! projects onto the stored spine.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use super::{add, dot, norm, scale, sub, to3, unit, Side, Solver, Spine, SpineDomain, Vec3};

/// Contact deviation, in millimetres, at which a solved centre is exact
/// enough to refine a chart against.
const CENTER_DEVIATION_MM: f64 = 1.0e-8;
/// Newton steps of one nearest-centre search.
const NEAREST_STEPS: usize = 32;
/// Tangential residual, in millimetres, at which a nearest-centre search has
/// converged.
const NEAREST_TOLERANCE_MM: f64 = 1.0e-10;
/// Central-difference step along the spine, as a share of its domain.
const DIFFERENCE_STEP: f64 = 1.0e-6;
/// Centre solves one ball may spend.
// resource-cap: MAX_CENTER_SOLVES = 4
const MAX_CENTER_SOLVES: usize = 1 << 18;

/// What a constant-radius rolling-ball blend states, in model millimetres.
#[derive(Clone, Copy)]
pub(crate) struct BallInputs<'a> {
    /// The stored chart of the centre locus.
    pub(crate) spine: &'a CurveGeometry,
    /// The two support surfaces, in stored order.
    pub(crate) supports: [&'a SolvedSurfaceGeometry; 2],
    /// Ball radius.
    pub(crate) radius: f64,
}

/// One rolling ball and the work spent on it.
pub(crate) struct Ball<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    inputs: BallInputs<'a>,
    spine: Spine<'a>,
    sides: [Side; 2],
    radius: f64,
    domain: [f64; 2],
    periodic: bool,
    /// The spine parameter of the last nearest centre, which seeds the next
    /// search.
    last: Cell<Option<f64>>,
    solves: Cell<usize>,
    refusal: RefCell<Option<CodecError>>,
}

impl<'a, 'c> Ball<'a, 'c> {
    /// The ball of `inputs`, or `None` when its spine is not a bounded or
    /// closed solved curve or its radius is not positive.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(crate) fn new(
        ctx: &'a DecodeContext<'c>,
        inputs: BallInputs<'a>,
    ) -> Result<Option<Self>, CodecError> {
        if !(inputs.radius.is_finite() && inputs.radius > 0.0) {
            return Ok(None);
        }
        let Some(spine) = Spine::new(ctx, inputs.spine)? else {
            return Ok(None);
        };
        let (domain, periodic) = match spine.domain {
            SpineDomain::Bounded(range) => (range, false),
            SpineDomain::Periodic(range) => (range, true),
            SpineDomain::Line => return Ok(None),
        };
        let sides = inputs.supports.map(|support| Side::Surface {
            surface: SurfaceGeometry::Solved(support.clone()),
            distance: 0.0,
        });
        Ok(Some(Self {
            ctx,
            inputs,
            spine,
            sides,
            radius: inputs.radius,
            domain,
            periodic,
            last: Cell::new(None),
            solves: Cell::new(0),
            refusal: RefCell::new(None),
        }))
    }

    /// What the blend states.
    pub(crate) const fn inputs(&self) -> BallInputs<'a> {
        self.inputs
    }

    /// The first resource refusal an evaluation met.
    pub(crate) fn take_refusal(&self) -> Option<CodecError> {
        self.refusal.borrow_mut().take()
    }

    fn held<T>(&self, result: Result<Option<T>, CodecError>) -> Option<T> {
        match result {
            Ok(value) => value,
            Err(error) => {
                self.refusal.borrow_mut().get_or_insert(error);
                None
            }
        }
    }

    /// The centre and the contacts, in support order, of the ball at spine
    /// parameter `s`.
    fn ball(&self, s: f64) -> Option<(Vec3, [Vec3; 2])> {
        let spent = self.solves.get();
        if spent >= MAX_CENTER_SOLVES {
            return None;
        }
        self.solves.set(spent + 1);
        let solver = Solver {
            ctx: self.ctx,
            radius: self.radius,
            supports: [&self.sides[0], &self.sides[1]],
            spine: &self.spine,
            extent: self.domain,
            full_period: self.periodic,
            sections: BTreeMap::new(),
        };
        let section = self.held(solver.solve_ball(s, [None, None]))?;
        (section.deviation <= CENTER_DEVIATION_MM).then_some((section.center, section.contacts))
    }

    /// A spine parameter held to a bounded domain; a closed spine's point
    /// wraps its parameter.
    fn clamp(&self, s: f64) -> f64 {
        if self.periodic {
            s
        } else {
            s.clamp(self.domain[0], self.domain[1])
        }
    }

    /// The spine parameter where `curve` is nearest `point`, the curve's
    /// point there and its derivative, by Newton steps on
    /// `c'(s)·(p − c(s))` from the last search or from the projection onto
    /// the stored spine.
    fn nearest_on(
        &self,
        point: Vec3,
        curve: impl Fn(f64) -> Option<Vec3>,
    ) -> Option<(f64, Vec3, Vec3)> {
        let projected = self.held(self.spine.project(self.ctx, point))?;
        let mut s = match self.last.get() {
            Some(last) if norm(sub(curve(last)?, point)) <= norm(sub(curve(projected)?, point)) => {
                last
            }
            _ => projected,
        };
        let step = (self.domain[1] - self.domain[0]) * DIFFERENCE_STEP;
        if !(step > 0.0 && step.is_finite()) {
            return None;
        }
        let mut best: Option<(f64, (f64, Vec3, Vec3))> = None;
        for _ in 0..NEAREST_STEPS {
            let (behind, ahead) = (self.clamp(s - step), self.clamp(s + step));
            let (at, before, after) = (curve(s)?, curve(behind)?, curve(ahead)?);
            let width = ahead - behind;
            if width <= 0.0 || width.is_nan() {
                return None;
            }
            let derivative = scale(sub(after, before), width.recip());
            let speed = dot(derivative, derivative);
            if !(speed > 0.0 && speed.is_finite()) {
                return None;
            }
            let offset = sub(point, at);
            let residual = dot(derivative, offset);
            let tangential = residual.abs() / speed.sqrt();
            if best.as_ref().is_none_or(|(least, _)| tangential < *least) {
                best = Some((tangential, (s, at, derivative)));
            }
            if tangential <= NEAREST_TOLERANCE_MM {
                break;
            }
            // `c''·(p − c)` from the second difference of the samples.
            let curving = if behind == s - step && ahead == s + step {
                dot(add(sub(after, at), sub(before, at)), offset) / (step * step)
            } else {
                0.0
            };
            let reach = norm(offset) / speed.sqrt();
            let denominator = speed - curving;
            let delta = if denominator > 0.0 {
                (residual / denominator).clamp(-reach, reach)
            } else {
                residual / speed
            };
            let next = self.clamp(s + delta);
            if next == s {
                break;
            }
            s = next;
        }
        let (_, found) = best?;
        self.last.set(Some(found.0));
        Some(found)
    }

    /// The point of the ball's pipe surface nearest `point` and the unit
    /// normal there, pointing away from the centre locus.
    pub(crate) fn pipe_foot(&self, point: Point3) -> Option<(Point3, Vector3)> {
        let (_, center, _) = self.nearest_on(to3(point), |s| Some(self.ball(s)?.0))?;
        let normal = unit(sub(to3(point), center))?;
        let foot = add(center, scale(normal, self.radius));
        Some((
            Point3::new(foot[0], foot[1], foot[2]),
            Vector3::new(normal[0], normal[1], normal[2]),
        ))
    }

    /// The point of the contact track on support `side` nearest `point`, and
    /// the track's unit tangent there.
    pub(crate) fn track_point(&self, side: usize, point: Point3) -> Option<(Point3, Vector3)> {
        let (_, contact, derivative) =
            self.nearest_on(to3(point), |s| self.ball(s)?.1.get(side).copied())?;
        let tangent = unit(derivative)?;
        Some((
            Point3::new(contact[0], contact[1], contact[2]),
            Vector3::new(tangent[0], tangent[1], tangent[2]),
        ))
    }
}

#[cfg(test)]
mod tests;
