// SPDX-License-Identifier: Apache-2.0
//! Solved caches for constant-radius rolling-ball blends.
//!
//! A `00 38` blend states its two supports, its spine and its radius, and no
//! surface (`parasolid.md` §6.5).
//! The cache sweeps the ball's circular section along the spine between the
//! two contact points: a rational surface, quadratic across the section from
//! the contact on the first support to the contact on the second, and cubic
//! along the spine. Its oriented normal points away from the ball centre.

use cadmpeg_ir::math::array::cross;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::{PI, TAU};

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::bezier::cubic_through;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::{Point2, Point3};

use super::blend_patches::{build_surface, spline_closes, BlendPatch, SectionPoles, SpineExtent};
use crate::xt::emitted::evaluate;

// resource-cap: MAX_PATCHES = 4
const MAX_PATCHES: usize = 512;
const SEED_PATCHES: usize = 4;
const SPINE_SAMPLES: usize = 256;
const PROJECTION_STEPS: usize = 80;
const EDGE_SAMPLES: usize = 32;
const CONTACT_RELATIVE_TOLERANCE: f64 = 1.0e-3;
const CENTER_RELATIVE_TOLERANCE: f64 = 1.0e-10;
const CENTER_STEPS: usize = 16;
const MIN_SECTION_ANGLE: f64 = 1.0e-6;
const TANGENT_STEP: f64 = 1.0e-6;
const BREAK_MERGE_SHARE: f64 = 1.0e-6;
const NODE_FRACTIONS: [f64; 4] = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
const PROBE_U: [f64; 3] = [1.0 / 6.0, 0.5, 5.0 / 6.0];
const PROBE_V: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
/// Distance in millimetres, beyond the cache's fit tolerance, at which a
/// face vertex is off the cache: the linear resolution, `1e-8` m.
const VERTEX_ALLOWANCE: f64 = 1.0e-5;
const VERTEX_SEEDS_V: [f64; 3] = [0.0, 0.5, 1.0];

type Vec3 = [f64; 3];
type Homogeneous = [f64; 4];

pub(crate) struct ProjectedSpine<'a> {
    pub(crate) curve: &'a CurveGeometry,
    samples: OnceCell<Vec<Option<Vec3>>>,
    parameters: RefCell<HashMap<[u64; 3], Option<f64>, FastBuildHasher>>,
}

impl<'a> ProjectedSpine<'a> {
    pub(crate) fn new(curve: &'a CurveGeometry) -> Self {
        Self {
            curve,
            samples: OnceCell::new(),
            parameters: RefCell::default(),
        }
    }
}

pub(crate) struct BlendInputs<'a> {
    pub(crate) spine: &'a ProjectedSpine<'a>,
    pub(crate) supports: [&'a SolvedSurfaceGeometry; 2],
    pub(crate) radius: f64,
    pub(crate) boundary: &'a [Point3],
    pub(crate) vertices: &'a [Point3],
    pub(crate) tolerance: f64,
}

pub(crate) const BLEND_VERTEX_MISS_RADIUS_FRACTION: f64 = 0.25;

#[derive(Clone)]
pub(crate) struct BlendCache {
    pub(crate) surface: NurbsSurface,
    pub(crate) fit_tolerance: f64,
}

pub(crate) fn sample_edge(
    ctx: &DecodeContext<'_>,
    curve: &CurveGeometry,
    range: Option<[f64; 2]>,
    ends: Option<[Point3; 2]>,
    boundary: &mut Vec<Point3>,
    covered: &mut Vec<Point3>,
) -> Result<(), CodecError> {
    let (range, stated) = match (range, curve, ends) {
        (Some(range), _, _) => (range, true),
        (
            None,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)),
            _,
        ) => ([0.0, TAU], true),
        (None, CurveGeometry::Solved(SolvedCurveGeometry::Line(line)), Some(ends)) => {
            let origin = line.origin().get();
            let direction = *line.direction().as_raw();
            let span = ends.map(|end| {
                (end.x - origin.x) * direction.x
                    + (end.y - origin.y) * direction.y
                    + (end.z - origin.z) * direction.z
            });
            (span, false)
        }
        (None, _, _) => return Ok(()),
    };
    let start = boundary.len();
    for index in 0..=EDGE_SAMPLES {
        let fraction = fraction_of(index, EDGE_SAMPLES);
        if let Some(point) = evaluate::curve_point(ctx, curve, lerp(range, fraction))? {
            boundary.push(point.get());
        }
    }
    if stated {
        covered.extend_from_slice(&boundary[start..]);
    }
    Ok(())
}

#[derive(Clone)]
pub(crate) struct SolvedBlend {
    pub(crate) cache: BlendCache,
    pub(crate) holds: bool,
}

pub(crate) type StretchFit = Result<Option<BlendCache>, CodecError>;

pub(crate) fn solve(
    ctx: &DecodeContext<'_>,
    inputs: &BlendInputs<'_>,
    mut fit_stretch: impl FnMut(SpineExtent, &dyn Fn() -> StretchFit) -> StretchFit,
) -> Result<Option<SolvedBlend>, CodecError> {
    if !(inputs.radius.is_finite() && inputs.radius > 0.0) || inputs.boundary.is_empty() {
        return Ok(None);
    }
    let Some(spine) = Spine::new(ctx, inputs.spine)? else {
        return Ok(None);
    };
    let mut parameters = Vec::with_capacity(inputs.boundary.len());
    for point in inputs.boundary {
        let Some(parameter) = spine.project(ctx, to3(*point))? else {
            return Ok(None);
        };
        parameters.push(parameter);
    }
    let Some(extent) = SpineExtent::spanned(&parameters, spine.period()) else {
        return Ok(None);
    };
    let widened = spine.widen(extent);
    for stretch in [widened, extent] {
        if let Some(cache) = fit_stretch(stretch, &|| solve_over(ctx, inputs, &spine, stretch))? {
            let holds = passes_through(ctx, &cache, &spine, stretch.range, inputs.vertices)?;
            return Ok(Some(SolvedBlend { cache, holds }));
        }
        if widened == extent {
            break;
        }
    }
    Ok(None)
}

enum Side {
    /// A support surface, or its offset by `distance` along its natural
    /// normal.
    Surface {
        surface: SurfaceGeometry,
        distance: f64,
    },
}

impl Side {
    fn foot(
        &self,
        ctx: &DecodeContext<'_>,
        center: Vec3,
        seed: Option<Point2>,
        span_hint: &mut Option<[usize; 2]>,
    ) -> Result<Option<(Vec3, Option<Point2>)>, CodecError> {
        match self {
            Self::Surface { surface, distance } => {
                foot(ctx, surface, *distance, center, seed, span_hint)
            }
        }
    }
}

pub(crate) fn vertex_miss(
    ctx: &DecodeContext<'_>,
    cache: &BlendCache,
    spine: &ProjectedSpine<'_>,
    vertices: &[Point3],
) -> Result<Option<f64>, CodecError> {
    let Some(spine) = Spine::new(ctx, spine)? else {
        return Ok(None);
    };
    let Some((parameters, extent)) = projections(ctx, &spine, vertices)? else {
        return Ok(None);
    };
    largest_miss(ctx, cache, &spine, extent, vertices, Some(&parameters)).map(Some)
}

pub(crate) fn covers(
    ctx: &DecodeContext<'_>,
    cache: &BlendCache,
    spine: &ProjectedSpine<'_>,
    points: &[Point3],
    allowed: f64,
) -> Result<Option<bool>, CodecError> {
    let Some(spine) = Spine::new(ctx, spine)? else {
        return Ok(None);
    };
    let Some((parameters, extent)) = projections(ctx, &spine, points)? else {
        return Ok(None);
    };
    let mut preferred_seed = 0_usize;
    for (point, parameter) in points.iter().zip(parameters) {
        let along = spine.within(parameter, extent);
        if point_miss_hinted(ctx, cache, *point, along, allowed, &mut preferred_seed)? > allowed {
            return Ok(Some(false));
        }
    }
    Ok(Some(true))
}

type Projections = (Vec<f64>, [f64; 2]);

fn projections(
    ctx: &DecodeContext<'_>,
    spine: &Spine<'_>,
    points: &[Point3],
) -> Result<Option<Projections>, CodecError> {
    let mut parameters = Vec::with_capacity(points.len());
    for point in points {
        let Some(parameter) = spine.project(ctx, to3(*point))? else {
            return Ok(None);
        };
        parameters.push(parameter);
    }
    Ok(SpineExtent::spanned(&parameters, spine.period()).map(|extent| (parameters, extent.range)))
}

fn passes_through(
    ctx: &DecodeContext<'_>,
    cache: &BlendCache,
    spine: &Spine<'_>,
    extent: [f64; 2],
    vertices: &[Point3],
) -> Result<bool, CodecError> {
    let threshold = cache.fit_tolerance + VERTEX_ALLOWANCE;
    let miss = largest_miss_within(ctx, cache, spine, extent, vertices, None, Some(threshold))?;
    Ok(miss <= threshold)
}

fn largest_miss(
    ctx: &DecodeContext<'_>,
    cache: &BlendCache,
    spine: &Spine<'_>,
    extent: [f64; 2],
    vertices: &[Point3],
    projected: Option<&[f64]>,
) -> Result<f64, CodecError> {
    largest_miss_within(ctx, cache, spine, extent, vertices, projected, None)
}

fn largest_miss_within(
    ctx: &DecodeContext<'_>,
    cache: &BlendCache,
    spine: &Spine<'_>,
    extent: [f64; 2],
    vertices: &[Point3],
    projected: Option<&[f64]>,
    stop_above: Option<f64>,
) -> Result<f64, CodecError> {
    let enough = stop_above.unwrap_or(f64::NEG_INFINITY);
    let mut largest: f64 = 0.0;
    let mut preferred_seed = 0_usize;
    for (index, vertex) in vertices.iter().enumerate() {
        let parameter = match projected {
            Some(parameters) => Some(parameters[index]),
            None => spine.project(ctx, to3(*vertex))?,
        };
        let along = parameter.map_or(lerp(extent, 0.5), |value| spine.within(value, extent));
        let miss = point_miss_hinted(ctx, cache, *vertex, along, enough, &mut preferred_seed)?;
        largest = largest.max(miss);
        if let Some(threshold) = stop_above {
            if miss > threshold {
                break;
            }
        }
    }
    Ok(largest)
}

fn point_miss_hinted(
    ctx: &DecodeContext<'_>,
    cache: &BlendCache,
    vertex: Point3,
    along: f64,
    enough: f64,
    preferred_seed: &mut usize,
) -> Result<f64, CodecError> {
    let point = to3(vertex);
    let first = (*preferred_seed).min(VERTEX_SEEDS_V.len() - 1);
    let mut order = [None; 4];
    let mut pos = 0_usize;
    order[pos] = Some((Some(first), Some(Point2::new(along, VERTEX_SEEDS_V[first]))));
    pos += 1;
    for (idx, &across) in VERTEX_SEEDS_V.iter().enumerate() {
        if idx != first {
            order[pos] = Some((Some(idx), Some(Point2::new(along, across))));
            pos += 1;
        }
    }
    order[pos] = Some((None, None));
    let mut nearest = f64::INFINITY;
    let mut span_hint = None;
    for (seed_idx, seed) in order.into_iter().flatten() {
        let foot = if let Some(uv_seed) = seed {
            match evaluate::local_nurbs_surface_foot(
                ctx,
                &cache.surface,
                vertex,
                uv_seed,
                &mut span_hint,
                false,
            )? {
                Some((found, _, _)) => Some(found),
                None => evaluate::nurbs_surface_parameter_and_point_near_point(
                    ctx,
                    &cache.surface,
                    vertex,
                    Some(uv_seed),
                )?
                .map(|(_, found)| found.get()),
            }
        } else {
            evaluate::nurbs_surface_parameter_and_point_near_point(
                ctx,
                &cache.surface,
                vertex,
                None,
            )?
            .map(|(_, found)| found.get())
        };
        if let Some(foot) = foot {
            let distance = norm(sub(to3(foot), point));
            nearest = nearest.min(distance);
            if nearest <= enough {
                if let Some(idx) = seed_idx {
                    *preferred_seed = idx;
                }
                break;
            }
        }
    }
    Ok(nearest)
}

fn solve_over(
    ctx: &DecodeContext<'_>,
    inputs: &BlendInputs<'_>,
    spine: &Spine<'_>,
    extent: SpineExtent,
) -> Result<Option<BlendCache>, CodecError> {
    let [first, second] = inputs.supports.map(|support| Side::Surface {
        surface: SurfaceGeometry::Solved(support.clone()),
        distance: 0.0,
    });
    let mut solver = Solver {
        ctx,
        radius: inputs.radius,
        supports: [&first, &second],
        spine,
        extent: extent.range,
        full_period: extent.full_period,
        sections: BTreeMap::new(),
    };
    let mut pending = solver.seed_ranges(extent.range);
    let mut accepted: Vec<BlendPatch> = Vec::new();
    let mut fit_error = 0.0_f64;
    while let Some(range) = pending.pop() {
        if accepted.len() + pending.len() >= MAX_PATCHES {
            return Ok(None);
        }
        let Some((patch, error)) = solver.fit(range)? else {
            return Ok(None);
        };
        if error <= inputs.tolerance {
            fit_error = fit_error.max(error);
            accepted.push(patch);
            continue;
        }
        let middle = lerp(range, 0.5);
        if !(middle > range[0] && middle < range[1]) {
            return Ok(None);
        }
        pending.push([middle, range[1]]);
        pending.push([range[0], middle]);
    }
    accepted.sort_by(|left, right| left.range[0].total_cmp(&right.range[0]));
    let deviation = solver
        .sections
        .values()
        .map(|section| section.deviation)
        .fold(0.0, f64::max);
    Ok(
        build_surface(&accepted, extent.full_period).map(|surface| BlendCache {
            surface,
            fit_tolerance: fit_error + deviation,
        }),
    )
}

#[derive(Clone, Copy)]
enum SpineDomain {
    /// An unbounded line, projected in closed form.
    Line,
    /// A bounded open curve.
    Bounded([f64; 2]),
    /// A closed curve over one period.
    Periodic([f64; 2]),
}

struct Spine<'a> {
    projected: &'a ProjectedSpine<'a>,
    domain: SpineDomain,
    /// Interior knots of a NURBS spine, where its derivatives can jump.
    knots: Vec<f64>,
}

impl<'a> Spine<'a> {
    fn new(
        ctx: &DecodeContext<'_>,
        projected: &'a ProjectedSpine<'a>,
    ) -> Result<Option<Self>, CodecError> {
        let CurveGeometry::Solved(solved) = projected.curve else {
            return Ok(None);
        };
        let (domain, knots) = match solved {
            SolvedCurveGeometry::Line(_) => (SpineDomain::Line, Vec::new()),
            SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => {
                (SpineDomain::Periodic([0.0, TAU]), Vec::new())
            }
            SolvedCurveGeometry::Nurbs(nurbs) => {
                let knots = nurbs.knots().as_slice();
                let Ok(degree) = usize::try_from(nurbs.degree()) else {
                    return Ok(None);
                };
                let (Some(&first), Some(&last)) =
                    (knots.get(degree), knots.get(nurbs.pole_count()))
                else {
                    return Ok(None);
                };
                if first >= last {
                    return Ok(None);
                }
                let interior = knots
                    .iter()
                    .copied()
                    .filter(|knot| *knot > first && *knot < last)
                    .collect::<Vec<_>>();
                let domain = match spline_closes(ctx, solved, nurbs, [first, last])? {
                    Some(true) => SpineDomain::Periodic([first, last]),
                    Some(false) => SpineDomain::Bounded([first, last]),
                    None => return Ok(None),
                };
                (domain, interior)
            }
            _ => return Ok(None),
        };
        Ok(Some(Self {
            projected,
            domain,
            knots,
        }))
    }

    fn point(&self, ctx: &DecodeContext<'_>, parameter: f64) -> Result<Option<Vec3>, CodecError> {
        let parameter = match self.domain {
            SpineDomain::Periodic([first, last]) => {
                first + (parameter - first).rem_euclid(last - first)
            }
            SpineDomain::Line | SpineDomain::Bounded(_) => parameter,
        };
        Ok(evaluate::curve_point(ctx, self.projected.curve, parameter)?
            .map(|point| to3(point.get())))
    }

    fn project(&self, ctx: &DecodeContext<'_>, point: Vec3) -> Result<Option<f64>, CodecError> {
        let key = point.map(f64::to_bits);
        if let Some(known) = self.projected.parameters.borrow().get(&key) {
            return Ok(*known);
        }
        let parameter = self.search(ctx, point)?;
        self.projected
            .parameters
            .borrow_mut()
            .insert(key, parameter);
        Ok(parameter)
    }

    /// [`Self::project`] for a point not projected before.
    fn search(&self, ctx: &DecodeContext<'_>, point: Vec3) -> Result<Option<f64>, CodecError> {
        let [first, last] = match self.domain {
            SpineDomain::Line => {
                let (Some(origin), Some(unit)) = (self.point(ctx, 0.0)?, self.point(ctx, 1.0)?)
                else {
                    return Ok(None);
                };
                let direction = sub(unit, origin);
                let length = dot(direction, direction);
                if length <= 0.0 {
                    return Ok(None);
                }
                return Ok(Some(dot(sub(point, origin), direction) / length));
            }
            SpineDomain::Bounded(range) | SpineDomain::Periodic(range) => range,
        };
        let samples = match self.projected.samples.get() {
            Some(samples) => samples,
            None => {
                let samples = (0..=SPINE_SAMPLES)
                    .map(|index| {
                        self.point(ctx, lerp([first, last], fraction_of(index, SPINE_SAMPLES)))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                self.projected.samples.get_or_init(|| samples)
            }
        };
        let mut best: Option<(usize, f64)> = None;
        for (index, sample) in samples.iter().enumerate() {
            let Some(sample) = *sample else {
                continue;
            };
            let distance = norm(sub(sample, point));
            if best.is_none_or(|(_, nearest)| distance < nearest) {
                best = Some((index, distance));
            }
        }
        let Some((index, _)) = best else {
            return Ok(None);
        };
        let step = (last - first) / f64_from_index(SPINE_SAMPLES).unwrap_or(f64::NAN);
        let centre = lerp([first, last], fraction_of(index, SPINE_SAMPLES));
        let (mut low, mut high) = (centre - step, centre + step);
        if let SpineDomain::Bounded(_) = self.domain {
            low = low.max(first);
            high = high.min(last);
        }
        let ratio = (5.0_f64.sqrt() - 1.0) / 2.0;
        let mut kept = None;
        for _ in 0..PROJECTION_STEPS {
            let left = high - ratio * (high - low);
            let right = low + ratio * (high - low);
            if left == low && right == high {
                break;
            }
            let distance = |parameter: f64| {
                if let Some((bits, distance)) = kept {
                    if parameter.to_bits() == bits {
                        return Ok(Some(distance));
                    }
                }
                Ok::<_, CodecError>(self.point(ctx, parameter)?.map(|at| norm(sub(at, point))))
            };
            let (Some(at_left), Some(at_right)) = (distance(left)?, distance(right)?) else {
                return Ok(None);
            };
            if at_left <= at_right {
                high = right;
                kept = Some((left.to_bits(), at_left));
            } else {
                low = left;
                kept = Some((right.to_bits(), at_right));
            }
        }
        let parameter = 0.5 * (low + high);
        Ok(Some(match self.domain {
            SpineDomain::Periodic([first, last]) => {
                first + (parameter - first).rem_euclid(last - first)
            }
            SpineDomain::Line | SpineDomain::Bounded(_) => parameter,
        }))
    }

    fn within(&self, parameter: f64, extent: [f64; 2]) -> f64 {
        let parameter = match self.domain {
            SpineDomain::Periodic([first, last]) => {
                extent[0] + (parameter - extent[0]).rem_euclid(last - first)
            }
            SpineDomain::Line | SpineDomain::Bounded(_) => parameter,
        };
        parameter.clamp(extent[0], extent[1])
    }

    fn period(&self) -> Option<f64> {
        match self.domain {
            SpineDomain::Periodic([first, last]) => Some(last - first),
            SpineDomain::Line | SpineDomain::Bounded(_) => None,
        }
    }

    fn widen(&self, extent: SpineExtent) -> SpineExtent {
        let widened = extent.widened(self.period());
        match self.domain {
            SpineDomain::Bounded(domain) => widened.within(domain),
            SpineDomain::Line | SpineDomain::Periodic(_) => widened,
        }
    }
}

struct Section {
    center: Vec3,
    /// The contacts by support.
    contacts: [Vec3; 2],
    /// Support parameters by support, which seed the next section.
    seeds: [Option<Point2>; 2],
    /// Span hints by support for local NURBS foot projection.
    span_hints: [Option<[usize; 2]>; 2],
    /// Largest difference between a contact distance and the radius.
    deviation: f64,
}

struct Solver<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    radius: f64,
    supports: [&'a Side; 2],
    spine: &'a Spine<'a>,
    extent: [f64; 2],
    full_period: bool,
    /// Solved sections by the bits of their spine parameter. The ordered map
    /// makes the nearest-section seed, and so the decode, deterministic.
    sections: BTreeMap<u64, Section>,
}

impl Solver<'_, '_> {
    fn section(&mut self, parameter: f64) -> Result<Option<&Section>, CodecError> {
        let parameter = if self.full_period && parameter == self.extent[1] {
            self.extent[0]
        } else {
            parameter
        };
        let key = parameter.to_bits();
        if !self.sections.contains_key(&key) {
            let Some(section) = self.solve_section(parameter)? else {
                return Ok(None);
            };
            self.sections.insert(key, section);
        }
        Ok(self.sections.get(&key))
    }

    fn solve_section(&self, parameter: f64) -> Result<Option<Section>, CodecError> {
        let key = parameter.to_bits();
        let sign = 1_u64 << 63;
        let opposite = if key < sign {
            self.sections.range(sign..).next()
        } else {
            self.sections
                .first_key_value()
                .filter(|(bits, _)| **bits < sign)
        };
        let (seeds, span_hints) = [
            self.sections.range(..key).next_back(),
            self.sections.range(key..).next(),
            opposite,
        ]
        .into_iter()
        .flatten()
        .min_by(|left, right| {
            let distance = |key: u64| (f64::from_bits(key) - parameter).abs();
            distance(*left.0)
                .total_cmp(&distance(*right.0))
                .then_with(|| left.0.cmp(right.0))
        })
        .map_or(([None, None], [None, None]), |(_, section)| {
            (section.seeds, section.span_hints)
        });
        self.solve_section_from(parameter, seeds, span_hints)
    }

    fn solve_section_from(
        &self,
        parameter: f64,
        mut seeds: [Option<Point2>; 2],
        mut span_hints: [Option<[usize; 2]>; 2],
    ) -> Result<Option<Section>, CodecError> {
        let (Some(stored), Some(tangent)) = (
            self.spine.point(self.ctx, parameter)?,
            self.tangent(parameter)?,
        ) else {
            return Ok(None);
        };
        let radius = self.radius;
        let mut center = stored;
        let mut best: Option<Section> = None;
        for _ in 0..CENTER_STEPS {
            let mut contacts = [[0.0; 3]; 2];
            let mut residuals = [0.0; 2];
            for (side, support) in self.supports.iter().enumerate() {
                let Some((contact, seed)) =
                    support.foot(self.ctx, center, seeds[side], &mut span_hints[side])?
                else {
                    return Ok(None);
                };
                contacts[side] = contact;
                seeds[side] = seed;
                residuals[side] = radius - norm(sub(center, contact));
            }
            let deviation = residuals[0].abs().max(residuals[1].abs());
            if best
                .as_ref()
                .is_none_or(|section| deviation < section.deviation)
            {
                best = Some(Section {
                    center,
                    contacts,
                    seeds,
                    span_hints,
                    deviation,
                });
            }
            if deviation <= radius * CENTER_RELATIVE_TOLERANCE {
                break;
            }
            let (Some(first), Some(second)) = (
                unit(sub(center, contacts[0])),
                unit(sub(center, contacts[1])),
            ) else {
                return Ok(None);
            };
            let determinant = dot(first, cross(second, tangent));
            if determinant.abs() <= f64::EPSILON || !determinant.is_finite() {
                return Ok(None);
            }
            let step = scale(
                add(
                    scale(cross(second, tangent), residuals[0]),
                    scale(cross(tangent, first), residuals[1]),
                ),
                determinant.recip(),
            );
            center = add(center, step);
        }
        Ok(best.filter(|section| {
            section.deviation <= radius * CONTACT_RELATIVE_TOLERANCE
                && norm(sub(section.center, stored)) <= radius
        }))
    }

    fn tangent(&self, parameter: f64) -> Result<Option<Vec3>, CodecError> {
        let step = (self.extent[1] - self.extent[0]) * TANGENT_STEP;
        let (Some(before), Some(after)) = (
            self.spine
                .point(self.ctx, (parameter - step).max(self.extent[0]))?,
            self.spine
                .point(self.ctx, (parameter + step).min(self.extent[1]))?,
        ) else {
            return Ok(None);
        };
        Ok(unit(sub(after, before)))
    }

    fn seed_ranges(&self, extent: [f64; 2]) -> Vec<[f64; 2]> {
        let mut breaks = vec![extent[0], extent[1]];
        let period = self.spine.period();
        for &knot in &self.spine.knots {
            for shift in [-1.0, 0.0, 1.0, 2.0] {
                let candidate = knot + period.map_or(0.0, |period| shift * period);
                if candidate > extent[0] && candidate < extent[1] {
                    breaks.push(candidate);
                }
            }
        }
        breaks.sort_by(f64::total_cmp);
        let merge = (extent[1] - extent[0]) * BREAK_MERGE_SHARE;
        let mut kept: Vec<f64> = Vec::with_capacity(breaks.len());
        for parameter in breaks {
            let apart = kept.last().is_none_or(|last| parameter - last > merge);
            if parameter == extent[1] {
                if !apart {
                    kept.pop();
                }
                kept.push(parameter);
            } else if apart {
                kept.push(parameter);
            }
        }
        let breaks = kept;
        let pieces = SEED_PATCHES.div_ceil(breaks.len() - 1).max(1);
        let mut ranges = Vec::new();
        for pair in breaks.windows(2) {
            if let [low, high] = *pair {
                for piece in 0..pieces {
                    ranges.push([
                        lerp([low, high], fraction_of(piece, pieces)),
                        lerp([low, high], fraction_of(piece + 1, pieces)),
                    ]);
                }
            }
        }
        ranges.reverse();
        ranges
    }

    fn fit(&mut self, range: [f64; 2]) -> Result<Option<(BlendPatch, f64)>, CodecError> {
        let mut nodes = [[[0.0; 4]; 3]; 4];
        for (node, fraction) in nodes.iter_mut().zip(NODE_FRACTIONS) {
            let Some(section) = self.section(lerp(range, fraction))? else {
                return Ok(None);
            };
            let Some(poles) = section_poles(section) else {
                return Ok(None);
            };
            *node = poles;
        }
        let mut poles = [[[0.0; 4]; 3]; 4];
        for column in 0..3 {
            let lane = [
                nodes[0][column],
                nodes[1][column],
                nodes[2][column],
                nodes[3][column],
            ];
            let bezier = cubic_through(lane);
            for (row, pole) in bezier.into_iter().enumerate() {
                if pole[3] <= 0.0 {
                    return Ok(None);
                }
                poles[row][column] = pole;
            }
        }
        let patch = BlendPatch { range, poles };
        let mut error = 0.0_f64;
        for fraction in PROBE_U {
            let Some(section) = self.section(lerp(range, fraction))? else {
                return Ok(None);
            };
            for across in PROBE_V {
                let Some(point) = patch.point(fraction, across) else {
                    return Ok(None);
                };
                error = error.max(arc_distance(point, section));
            }
        }
        Ok(Some((patch, error)))
    }
}

fn foot(
    ctx: &DecodeContext<'_>,
    support: &SurfaceGeometry,
    distance: f64,
    center: Vec3,
    seed: Option<Point2>,
    span_hint: &mut Option<[usize; 2]>,
) -> Result<Option<(Vec3, Option<Point2>)>, CodecError> {
    if distance == 0.0 {
        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = support {
            let point = Point3::new(center[0], center[1], center[2]);
            if let Some(uv_seed) = seed {
                if let Some((contact, _, uv)) =
                    evaluate::local_nurbs_surface_foot(ctx, nurbs, point, uv_seed, span_hint, true)?
                {
                    return Ok(Some((to3(contact), Some(uv))));
                }
            }
            return Ok(evaluate::nurbs_surface_parameter_and_point_near_point(
                ctx, nurbs, point, seed,
            )?
            .map(|(parameters, contact)| (to3(contact.get()), Some(parameters.get()))));
        }
    }
    let Some((parameters, seed)) = foot_parameters(ctx, support, center, seed)? else {
        return Ok(None);
    };
    if distance == 0.0 {
        let contact = evaluate::surface_point(ctx, support, parameters.u, parameters.v)?;
        return Ok(contact.map(|contact| (to3(contact.get()), seed)));
    }
    let Some(partials) = evaluate::surface_partials(ctx, support, parameters.u, parameters.v)?
    else {
        return Ok(None);
    };
    let partials = partials.into_raw();
    let Some(normal) = unit(cross(vector(partials.du), vector(partials.dv))) else {
        return Ok(None);
    };
    Ok(Some((
        add(to3(partials.point), scale(normal, distance)),
        seed,
    )))
}

fn foot_parameters(
    ctx: &DecodeContext<'_>,
    support: &SurfaceGeometry,
    center: Vec3,
    seed: Option<Point2>,
) -> Result<Option<(Point2, Option<Point2>)>, CodecError> {
    let SurfaceGeometry::Solved(solved) = support else {
        return Ok(None);
    };
    let point = Point3::new(center[0], center[1], center[2]);
    let parameters = match solved {
        SolvedSurfaceGeometry::Plane(_)
        | SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Sphere(_)
        | SolvedSurfaceGeometry::Torus(_) => {
            cadmpeg_ir::eval::analytic_surface_parameters_solved(solved, point)
                .map(cadmpeg_ir::units::FinitePoint2::get)
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            if cone.ratio().get() != 1.0 {
                return Ok(None);
            }
            let origin = to3(cone.origin().get());
            let axis = vector(*cone.frame().axis().as_raw());
            let reference = vector(*cone.frame().reference().as_raw());
            let offset = sub(center, origin);
            let along = dot(offset, axis);
            let across = dot(offset, reference);
            let transverse = dot(offset, cross(axis, reference));
            let slope = cone.half_angle().get().tan();
            let radius = cone.radius().get();
            let height =
                (along + slope * (across.hypot(transverse) - radius)) / (1.0 + slope * slope);
            if radius + height * slope <= 0.0 {
                return Ok(None);
            }
            Some(Point2::new(transverse.atan2(across), height))
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            let Some(parameters) =
                evaluate::nurbs_surface_parameter_near_point(ctx, nurbs, point, seed)?
            else {
                return Ok(None);
            };
            let parameters = parameters.get();
            return Ok(Some((parameters, Some(parameters))));
        }
        _ => None,
    };
    Ok(parameters.map(|parameters| (parameters, None)))
}

fn section_poles(section: &Section) -> Option<SectionPoles> {
    let [start, end] = section.contacts;
    let first = sub(start, section.center);
    let second = sub(end, section.center);
    let (first_length, second_length) = (norm(first), norm(second));
    let angle = norm(cross(first, second)).atan2(dot(first, second));
    if !(angle.is_finite() && angle <= PI - MIN_SECTION_ANGLE) {
        return None;
    }
    let weight = (0.5 * angle).cos();
    let bisector = unit(add(
        scale(first, first_length.recip()),
        scale(second, second_length.recip()),
    ))?;
    let radius = 0.5 * (first_length + second_length);
    let middle = add(section.center, scale(bisector, radius / weight));
    Some([
        homogeneous(start, 1.0),
        homogeneous(middle, weight),
        homogeneous(end, 1.0),
    ])
}

fn arc_distance(point: Vec3, section: &Section) -> f64 {
    let [start, end] = section.contacts;
    let first = sub(start, section.center);
    let second = sub(end, section.center);
    let ends = norm(sub(point, start)).min(norm(sub(point, end)));
    let (Some(normal), Some(first_unit)) = (unit(cross(first, second)), unit(first)) else {
        return ends;
    };
    let offset = sub(point, section.center);
    let height = dot(offset, normal);
    let planar = sub(offset, scale(normal, height));
    let angle = norm(cross(first, second)).atan2(dot(first, second));
    let position = dot(cross(first_unit, planar), normal).atan2(dot(first_unit, planar));
    if !(0.0..=angle).contains(&position) {
        return ends;
    }
    let radius = 0.5 * (norm(first) + norm(second));
    height.hypot(norm(planar) - radius)
}

fn fraction_of(index: usize, count: usize) -> f64 {
    match (f64_from_index(index), f64_from_index(count)) {
        (Some(index), Some(count)) if count > 0.0 => index / count,
        _ => f64::NAN,
    }
}

fn lerp(range: [f64; 2], fraction: f64) -> f64 {
    range[0] * (1.0 - fraction) + range[1] * fraction
}

fn to3(point: Point3) -> Vec3 {
    [point.x, point.y, point.z]
}

fn vector(vector: cadmpeg_ir::math::Vector3) -> Vec3 {
    [vector.x, vector.y, vector.z]
}

fn homogeneous(point: Vec3, weight: f64) -> Homogeneous {
    [
        point[0] * weight,
        point[1] * weight,
        point[2] * weight,
        weight,
    ]
}

fn add(left: Vec3, right: Vec3) -> Vec3 {
    [left[0] + right[0], left[1] + right[1], left[2] + right[2]]
}

fn sub(left: Vec3, right: Vec3) -> Vec3 {
    [left[0] - right[0], left[1] - right[1], left[2] - right[2]]
}

fn scale(vector: Vec3, factor: f64) -> Vec3 {
    [vector[0] * factor, vector[1] * factor, vector[2] * factor]
}

fn dot(left: Vec3, right: Vec3) -> f64 {
    left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
}

fn norm(vector: Vec3) -> f64 {
    dot(vector, vector).sqrt()
}

fn unit(vector: Vec3) -> Option<Vec3> {
    let length = norm(vector);
    (length > 0.0 && length.is_finite()).then(|| scale(vector, length.recip()))
}

#[cfg(test)]
mod tests;
