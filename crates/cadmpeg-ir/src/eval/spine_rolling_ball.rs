// SPDX-License-Identifier: Apache-2.0
//! Constant rolling-ball sections solved from a spine and analytic supports.
//!
//! The surface parameter `u` runs along the spine and `v` runs across the
//! section, from the contact on the first support at zero to the contact on the
//! second support at one.

use std::cell::RefCell;
use std::collections::HashMap;

use super::admission;
use super::admit_point;
use super::canal::{curve_follow, distance_hessian, section_rates, section_turn, surface_follow};
use super::circular_arc_first_order;
use super::edge_range::{closes_within_rounding, closure, parameter_in_closed_turn};
use super::foot::{surface_foot, FootAxis, FootSearch, SecondOrderJet};
use super::minor_circular_arc_point;
use super::model_curve_differential_by_id_inner;
use super::normal_pair::NormalPair;
use super::offset;
use super::section_rounding;
use super::swept::{SweepMotion, SweptSurface};
use super::EvaluationFailure;
use super::SurfaceFirstOrder;
use super::UNREACHED_POINT;
use crate::geometry::analytic::Nappe;
use crate::geometry::blends::{BlendCrossSection, BlendRadiusLaw};
use crate::geometry::nurbs::NurbsSurface;
use crate::geometry::surface_payloads::BlendSurfacePayload;
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::ids::{CurveId, SurfaceId};
use crate::math::natural_cubic::second_derivatives;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::scalar::ParameterInterval;
use crate::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_core::convert::f64_from_index;

const SECTION_ITERATIONS: usize = 64;
const SECTION_PLAIN_ITERATIONS: usize = 8;
const SECTION_RESIDUAL: f64 = 1.0e-10;
const SECTION_PLANE_RESIDUAL: f64 = 1.0e-7;
const SECTION_MIN_DETERMINANT: f64 = 1.0e-12;
const PARALLEL_PLANE_COSINE: f64 = 0.05;
const INTERSECTION_MIN_DETERMINANT: f64 = 1.0e-9;
/// Longest distance from an intersection point to its foot on a surface. A
/// longer one is past the border of the surface.
const INTERSECTION_FOOT_DISTANCE: f64 = 1.0e-5;
/// Widest gap between two surfaces that touch.
const CONTACT_GAP: f64 = 1.0e-6;
/// Least relative curvature, per length unit, of two surfaces that do not
/// coincide around a contact.
const CONTACT_LEAST_CURVATURE: f64 = 1.0e-9;
/// Largest ratio of the relative curvatures of surfaces that touch along a line.
const CONTACT_LINE_RATIO: f64 = 1.0e-3;
/// Least ratio of the lengths of the partials, and least sine of their angle,
/// where the parameters of a surface are not degenerate.
const LEAST_PARTIAL_RATIO: f64 = 1.0e-10;
/// Nodes that a closed chart repeats past each end. The effect of a node on
/// the spline is less than half at each next node.
const SEAM_NODES: usize = 32;
/// Steps of an intersection solve in which each foot on a rolling ball is itself
/// a section solve.
const BALL_INTERSECTION_ITERATIONS: usize = 16;
/// Distance in millimetres from a ball's contact to another surface within which
/// the ball touches that surface.
const RAIL_DISTANCE: f64 = 1.0e-8;
/// Pairs of support sides on which a ball can roll.
const BALL_STARTS: usize = 4;
/// Fraction of the radius within which one pair of support sides must fit a
/// point, and by which it must fit better than each other pair, before the solve
/// tries it first for later points.
const BALL_SIDE_MARGIN: f64 = 1.0e-3;
/// Sine of the angle between two directions below which they count as parallel.
const PARALLEL_SINE: f64 = 1.0e-6;
const NURBS_ITERATIONS: usize = 32;
const SPINE_SEARCH_STEPS: usize = 128;
const SPINE_BISECTIONS: usize = 48;
const SPINE_END_REACH: f64 = 0.5;
const DOMAIN_PADDING: f64 = 0.02;

#[derive(Debug, Clone, Copy)]
struct RollingBallSection {
    center: Point3,
    contacts: [Point3; 2],
}

type SolvedSections<T> = HashMap<(usize, u64), Option<T>>;

#[derive(Default)]
struct SectionMemo {
    fixed: SolvedSections<RollingBallSection>,
    moving: SolvedSections<(RollingBallSection, Option<SectionRates>)>,
}

thread_local! {
    static SECTION_MEMO: RefCell<Option<SectionMemo>> = const { RefCell::new(None) };
}

/// Run `body` while this thread keeps each solved section of a constant circular blend for
/// reuse. A section depends on `u` alone, and a sampled fit evaluates many `v` at each `u`, so
/// within the scope each section is solved once. The scope is for reads of one unchanging
/// model: the memo is keyed by payload address. Nested scopes share the outermost memo.
pub fn with_section_memo<R>(body: impl FnOnce() -> R) -> R {
    struct Scope {
        opened: bool,
    }
    impl Drop for Scope {
        fn drop(&mut self) {
            if self.opened {
                SECTION_MEMO.with(|memo| memo.borrow_mut().take());
            }
        }
    }
    let opened = SECTION_MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        let opened = memo.is_none();
        if opened {
            *memo = Some(SectionMemo::default());
        }
        opened
    });
    let _scope = Scope { opened };
    body()
}

fn memoized_section<T: Copy>(
    sections: fn(&mut SectionMemo) -> &mut SolvedSections<T>,
    payload: &BlendSurfacePayload,
    u: f64,
    solve: impl FnOnce() -> Result<Option<T>, EvaluationFailure<Point3>>,
) -> Result<Option<T>, EvaluationFailure<Point3>> {
    let key = (std::ptr::from_ref(payload).addr(), u.to_bits());
    let known = SECTION_MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        memo.as_mut()
            .and_then(|memo| sections(memo).get(&key).copied())
    });
    if let Some(section) = known {
        return Ok(section);
    }
    let section = solve()?;
    SECTION_MEMO.with(|memo| {
        if let Some(memo) = memo.borrow_mut().as_mut() {
            sections(memo).insert(key, section);
        }
    });
    Ok(section)
}

struct SpineBlend<'ir, 'payload> {
    supports: [SectionSupport<'ir>; 2],
    seeds: SpineSeeds<'payload>,
    radius: f64,
}

impl<'ir, 'payload> SpineBlend<'ir, 'payload> {
    fn over_supports(
        admission: admission::EvaluationAdmission<'_, '_>,
        index: &crate::index::ModelIndex<'ir>,
        payload: &'payload BlendSurfacePayload,
    ) -> Result<Self, EvaluationFailure<Point3>> {
        let no_value = EvaluationFailure::NoValue;
        let spine = payload.spine().as_ref().ok_or(no_value)?;
        let [first, second] = payload.supports();
        let first = support_geometry(admission, index, &first.as_ref().ok_or(no_value)?.surface)?;
        let second = support_geometry(admission, index, &second.as_ref().ok_or(no_value)?.surface)?;
        Ok(Self {
            supports: [first, second],
            seeds: SpineSeeds::from_spine(admission, index, spine)?,
            radius: constant_radius(payload).ok_or(no_value)?,
        })
    }
}

fn constant_radius(payload: &BlendSurfacePayload) -> Option<f64> {
    match payload.radius() {
        BlendRadiusLaw::Constant { signed_radius } => Some(signed_radius.get().abs()),
        _ => None,
    }
}

fn has_circular_section(payload: &BlendSurfacePayload, u: f64, v: f64) -> bool {
    *payload.cross_section() == BlendCrossSection::Circular && u.is_finite() && v.is_finite()
}

pub(super) fn spine_rolling_ball_point(
    admission: admission::EvaluationAdmission<'_, '_>,
    index: &crate::index::ModelIndex<'_>,
    payload: &BlendSurfacePayload,
    u: f64,
    v: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    let no_value = EvaluationFailure::NoValue;
    let radius = constant_radius(payload)
        .filter(|_| has_circular_section(payload, u, v))
        .ok_or(no_value)?;
    let section = memoized_section(
        |memo| &mut memo.fixed,
        payload,
        u,
        || {
            let blend = SpineBlend::over_supports(admission, index, payload)?;
            let (seed, tangent) = blend.seeds.seed_at(admission, index, u)?;
            let solved = supported_section(admission, blend.supports, seed, tangent, radius)?;
            Ok(solved.map(|(section, _)| section))
        },
    )?
    .ok_or(no_value)?;
    let point = minor_circular_arc_point(
        section.center,
        section.contacts[0],
        section.contacts[1],
        radius,
        v,
    )
    .map_err(|failure| failure.map(|()| UNREACHED_POINT))?;
    admit_point(point)
}

/// The point of [`spine_rolling_ball_point`] and its partials along the spine
/// and across the section.
pub(super) fn spine_rolling_ball_first_order(
    admission: admission::EvaluationAdmission<'_, '_>,
    index: &crate::index::ModelIndex<'_>,
    payload: &BlendSurfacePayload,
    u: f64,
    v: f64,
) -> Result<SurfaceFirstOrder, EvaluationFailure<Point3>> {
    let no_value = EvaluationFailure::NoValue;
    let radius = constant_radius(payload)
        .filter(|_| has_circular_section(payload, u, v))
        .ok_or(no_value)?;
    let (section, rates) = memoized_section(
        |memo| &mut memo.moving,
        payload,
        u,
        || {
            let blend = SpineBlend::over_supports(admission, index, payload)?;
            let (seed, seed_rate) = blend.seeds.seed_at(admission, index, u)?;
            let solved = supported_section(admission, blend.supports, seed, seed_rate, radius)?;
            let Some((section, supports)) = solved else {
                return Ok(None);
            };
            let rates = supported_section_rates(&supports, &section, seed, seed_rate)?;
            Ok(Some((section, rates)))
        },
    )?
    .ok_or(no_value)?;
    let missing = Err(EvaluationFailure::NoValue);
    let (center_rate, contact_rates) = rates
        .map_or((missing, [missing; 2]), |(center, contacts)| {
            (Ok(center), contacts.map(Ok))
        });
    let SurfaceFirstOrder { point, first } = circular_arc_first_order(
        section.center,
        center_rate,
        [0, 1].map(|side| (section.contacts[side], contact_rates[side])),
        radius,
        Ok(0.0),
        v,
    )?;
    Ok(SurfaceFirstOrder {
        point,
        first: first.map(|[across, along]| [along, across]),
    })
}

type SectionRates = (Vector3, [Vector3; 2]);

/// The derivatives of the centre and of both contacts of `section` where its
/// spine point `seed` moves at `seed_rate`.
fn supported_section_rates(
    supports: &[Support<'_, '_, '_>; 2],
    section: &RollingBallSection,
    seed: Point3,
    seed_rate: Vector3,
) -> Result<Option<SectionRates>, EvaluationFailure<Point3>> {
    let Some((pair, distances)) = NormalPair::from_contacts(section.center, section.contacts)
    else {
        return Ok(None);
    };
    let Some(axis) = pair.tangent() else {
        return Ok(None);
    };
    let follow = |side: usize| supports[side].follow(section.contacts[side], section.center);
    let (Some(first), Some(second)) = (follow(0)?, follow(1)?) else {
        return Ok(None);
    };
    let normals = pair.normals();
    let hessians = [
        distance_hessian(first, normals[0], 1.0 / distances[0]),
        distance_hessian(second, normals[1], 1.0 / distances[1]),
    ];
    let offset = difference(section.center, seed);
    let rates = section_rates(&pair, &hessians, offset, axis, seed_rate);
    Ok(rates.map(|rates| {
        let contact = |side: usize| rates.centre - rates.normals[side].scale(distances[side]);
        (rates.centre, [contact(0), contact(1)])
    }))
}

/// The `[u, v]` box that covers `points` on a constant circular blend.
///
/// `whole_spine` states that the face runs all the way around a closed spine.
///
/// # Errors
///
/// Returns the failure of an evaluation that could not complete. A point with no
/// section leaves the box undefined and yields `Ok(None)`.
pub fn spine_rolling_ball_domain(
    admission: admission::EvaluationAdmission<'_, '_>,
    index: &crate::index::ModelIndex<'_>,
    payload: &BlendSurfacePayload,
    points: &[Point3],
    whole_spine: bool,
) -> Result<Option<[[f64; 2]; 2]>, EvaluationFailure<Point3>> {
    if constant_radius(payload).is_none() {
        return Ok(None);
    }
    let SpineBlend {
        supports,
        seeds,
        radius,
    } = SpineBlend::over_supports(admission, index, payload)?;
    let spine = payload.spine().as_ref().ok_or(EvaluationFailure::NoValue)?;
    let Some((domain, periodic, closed)) = spine_domain(admission, index, spine)? else {
        return Ok(None);
    };
    let mut spine_parameters = Vec::with_capacity(points.len());
    let mut section_parameters = Vec::with_capacity(points.len());
    for point in points {
        let Some(u) = spine_parameter(admission, index, &seeds, domain, *point)? else {
            return Ok(None);
        };
        let (seed, tangent) = seeds.seed_at(admission, index, u)?;
        let Some((section, _)) = supported_section(admission, supports, seed, tangent, radius)?
        else {
            return Ok(None);
        };
        let Some(v) = section_parameter(section, *point) else {
            return Ok(None);
        };
        spine_parameters.push(u);
        section_parameters.push(v);
    }
    section_parameters.extend([0.0, 1.0]);
    let Some(v_range) = padded_range(&section_parameters) else {
        return Ok(None);
    };
    let u_range = if closed && whole_spine {
        Some(domain)
    } else if periodic {
        padded_range(&unwrapped(&spine_parameters, domain[1] - domain[0]))
    } else {
        padded_range(&spine_parameters)
    };
    Ok(u_range.map(|u_range| [u_range, v_range]))
}

const SEEDED_MISS: f64 = 1.0e-2;

struct Support<'surface, 'ctx, 'arena> {
    admission: admission::EvaluationAdmission<'ctx, 'arena>,
    geometry: Option<&'surface SurfaceGeometry>,
    edge: Option<&'surface SolvedCurveGeometry>,
    parameters: Option<[f64; 2]>,
    surface_token: Option<super::nurbs_projection::SurfaceToken>,
    sweep: Option<(&'surface SolvedCurveGeometry, Vector3, f64)>,
    nappe: Option<Nappe>,
}

impl<'surface, 'ctx, 'arena> Support<'surface, 'ctx, 'arena> {
    fn new(
        admission: admission::EvaluationAdmission<'ctx, 'arena>,
        geometry: &'surface SurfaceGeometry,
    ) -> Self {
        Self {
            admission,
            geometry: Some(geometry),
            edge: None,
            parameters: None,
            surface_token: None,
            sweep: None,
            nappe: None,
        }
    }

    fn from_section(
        admission: admission::EvaluationAdmission<'ctx, 'arena>,
        support: SectionSupport<'surface>,
    ) -> Self {
        match support {
            SectionSupport::Surface(geometry) => Self::new(admission, geometry),
            SectionSupport::Sweep {
                geometry,
                curve,
                direction,
                distance,
            } => {
                let mut support = Self::new(admission, geometry);
                support.sweep = Some((curve, direction, distance));
                support
            }
            SectionSupport::Edge(edge) => Self {
                admission,
                geometry: None,
                edge: Some(edge),
                parameters: None,
                surface_token: None,
                sweep: None,
                nappe: None,
            },
        }
    }

    fn nappe_at(&self, point: Point3) -> Option<Nappe> {
        self.geometry?.solved()?.nappe_at(point)
    }

    fn nappes(&self, point: Point3) -> impl Iterator<Item = Option<Nappe>> + Clone {
        let both = self.nappe.is_none() && self.nappe_at(point).is_some();
        let first = if both {
            Some(Nappe::Positive)
        } else {
            self.nappe
        };
        std::iter::once(first).chain(both.then_some(Some(Nappe::Negative)))
    }

    fn touch(
        &mut self,
        center: Point3,
        radius: f64,
    ) -> Result<Option<(f64, Option<Nappe>)>, EvaluationFailure<Point3>> {
        let held = self.nappe;
        let mut touched: Option<(f64, Option<Nappe>)> = None;
        for nappe in self.nappes(center) {
            self.nappe = nappe;
            let contact = self.closest_foot(center)?;
            let miss = contact
                .filter(|contact| self.holds(*contact))
                .map(|contact| (difference(center, contact).norm() - radius).abs());
            self.nappe = held;
            if let Some(miss) = miss {
                if touched.is_none_or(|(least, _)| least > SEEDED_MISS * radius && miss < least) {
                    touched = Some((miss, nappe));
                }
            }
        }
        Ok(touched)
    }

    fn holds(&self, contact: Point3) -> bool {
        self.nappe.is_none() || self.nappe_at(contact) == self.nappe
    }

    fn closest_foot(&mut self, point: Point3) -> Result<Option<Point3>, EvaluationFailure<Point3>> {
        Ok(self.closest_foot_and_partials(point)?.map(|(foot, _)| foot))
    }

    fn closest_foot_and_partials(
        &mut self,
        point: Point3,
    ) -> Result<Option<(Point3, Option<[FiniteVector3; 2]>)>, EvaluationFailure<Point3>> {
        if let Some((curve, direction, distance)) = self.sweep {
            let Some((foot, normal, parameter)) = sweep_foot(
                self.admission,
                curve,
                direction,
                point,
                self.parameters.map(|uv| uv[0]),
            )?
            else {
                return Ok(None);
            };
            if distance != 0.0 {
                let rail = swept_rail(self.admission, curve, direction, parameter)?;
                let scale = rail.scale_at(distance, normal);
                if !scale.is_finite() || scale <= SECTION_RESIDUAL {
                    return Ok(None);
                }
            }
            self.parameters = Some([parameter, 0.0]);
            return Ok(Some((offset(foot, &[(distance, normal)]), None)));
        }
        if let Some(edge) = self.edge {
            return Ok(closest_on_edge(edge, point).map(|foot| (foot, None)));
        }
        let geometry = self.geometry.ok_or(EvaluationFailure::NoValue)?;
        match geometry.solved() {
            Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                if super::nurbs_projection::has_active_store() {
                    let found = super::nurbs_projection::foot_with_token(
                        self.admission,
                        nurbs,
                        point,
                        self.parameters,
                        &mut self.surface_token,
                        || {
                            closest_nurbs_foot(
                                self.admission,
                                geometry,
                                nurbs,
                                point,
                                self.parameters,
                            )
                            .map(|found| found.map(|(p, uv, _)| (p, uv)))
                        },
                    )?;
                    self.parameters = found.map(|(_, uv)| uv);
                    Ok(found.map(|(foot, _)| (foot, None)))
                } else {
                    let found = closest_nurbs_foot(
                        self.admission,
                        geometry,
                        nurbs,
                        point,
                        self.parameters,
                    )?;
                    self.parameters = found.map(|(_, uv, _)| uv);
                    Ok(found.map(|(foot, _, partials)| (foot, partials)))
                }
            }
            Some(solved) => {
                self.nappe = self.nappe.or_else(|| solved.nappe_at(point));
                Ok(solved
                    .foot(point, self.nappe)
                    .map(|foot| (foot.get(), None)))
            }
            None => Ok(None),
        }
    }

    fn foot_and_normal(
        &mut self,
        point: Point3,
    ) -> Result<Option<(Point3, Vector3)>, EvaluationFailure<Point3>> {
        let Some((foot, partials)) = self.closest_foot_and_partials(point)? else {
            return Ok(None);
        };
        if let Some((curve, direction, _)) = self.sweep {
            let tangent = super::curve_derivative(
                self.admission,
                curve,
                self.parameters.ok_or(EvaluationFailure::NoValue)?[0],
                crate::eval::CurveDerivative::First,
            )
            .map_err(|failure| failure.map(|()| UNREACHED_POINT))?
            .get();
            return Ok(unit(tangent.cross(direction)).map(|normal| (foot, normal)));
        }
        let geometry = self.geometry.ok_or(EvaluationFailure::NoValue)?;
        let normal = match (geometry.solved(), self.parameters, partials) {
            (Some(SolvedSurfaceGeometry::Nurbs(_)), Some(_), Some([du, dv])) => {
                unit(du.get().cross(dv.get()))
            }
            (Some(SolvedSurfaceGeometry::Nurbs(_)), Some([u, v]), None) => {
                let [du, dv] = super::decode::Scratch::evaluate_solved(
                    self.admission,
                    geometry.solved(),
                    |scratch, geometry| super::surface_first_order_solved(scratch, geometry, u, v),
                )?
                .first
                .map_err(|failure| failure.map(|()| UNREACHED_POINT))?
                .map(FiniteVector3::get);
                unit(du.cross(dv))
            }
            (Some(solved), _, _) => solved.normal_at(foot).map(|normal| *normal.as_raw()),
            (None, _, _) => None,
        };
        Ok(normal.map(|normal| (foot, normal)))
    }

    /// The first and second partials of the support at `contact`, the foot that
    /// [`Self::closest_foot`] gave last. A sweep has only the part of the
    /// second partial along its normal. An edge has none.
    fn bend_at(&self, contact: Point3) -> Result<Option<Bends>, EvaluationFailure<Point3>> {
        if let Some((curve, direction, distance)) = self.sweep {
            let [parameter, _] = self.parameters.ok_or(EvaluationFailure::NoValue)?;
            let rail = swept_rail(self.admission, curve, direction, parameter)?;
            return Ok(unit(rail.tangent.cross(direction)).map(|normal| {
                let scale = rail.scale_at(distance, normal);
                let none = Vector3::new(0.0, 0.0, 0.0);
                Bends {
                    first: [rail.tangent.scale(scale), direction],
                    second: [normal.scale(scale * rail.bend.dot(normal)), none, none],
                }
            }));
        }
        let Some(solved) = self.geometry.and_then(|geometry| geometry.solved()) else {
            return Ok(None);
        };
        let parameters = self.parameters.or_else(|| {
            super::analytic_surface_parameters_solved(solved, contact).map(|at| [at.u, at.v])
        });
        let Some([u, v]) = parameters else {
            return Ok(None);
        };
        let jet = super::decode::Scratch::evaluate(self.admission, |scratch| {
            super::surface_jet_solved(scratch, solved, u, v)
        })?;
        let (Some(first), Some(second)) = (present(jet.first)?, present(jet.second)?) else {
            return Ok(None);
        };
        Ok(Some(Bends {
            first: FiniteVector3::raw_array(first),
            second: FiniteVector3::raw_array(second),
        }))
    }

    /// The derivative of the foot `contact` of `center` along `center`.
    fn follow(
        &self,
        contact: Point3,
        center: Point3,
    ) -> Result<Option<[Vector3; 3]>, EvaluationFailure<Point3>> {
        let reach = difference(contact, center);
        if let Some(edge) = self.edge {
            return Ok(edge_bend(edge, contact)
                .and_then(|[tangent, bend]| curve_follow(reach, tangent, bend)));
        }
        Ok(self
            .bend_at(contact)?
            .and_then(|Bends { first, second }| surface_follow(reach, first, second)))
    }
}

struct Bends {
    first: [Vector3; 2],
    second: [Vector3; 3],
}

impl Bends {
    /// The second fundamental form for `normal` on two tangent vectors `axes`,
    /// as its values on the pairs `[00, 01, 11]`. `None` at a pole.
    fn form(&self, normal: Vector3, axes: [Vector3; 2]) -> Option<[f64; 3]> {
        let [su, sv] = self.first;
        let [e, f, g] = [su.dot(su), su.dot(sv), sv.dot(sv)];
        let determinant = e * g - f * f;
        let least = LEAST_PARTIAL_RATIO * e.max(g);
        if !determinant.is_finite() || determinant <= least * least {
            return None;
        }
        let [first, second] = axes.map(|axis| {
            let (along_u, along_v) = (axis.dot(su), axis.dot(sv));
            [
                (g * along_u - f * along_v) / determinant,
                (e * along_v - f * along_u) / determinant,
            ]
        });
        let [uu, uv, vv] = self.second.map(|second| second.dot(normal));
        let on = |a: [f64; 2], b: [f64; 2]| {
            a[0] * b[0] * uu + (a[0] * b[1] + a[1] * b[0]) * uv + a[1] * b[1] * vv
        };
        Some([on(first, first), on(first, second), on(second, second)])
    }
}

struct SweptRail {
    /// Curve tangent across the sweep direction.
    tangent: Vector3,
    bend: Vector3,
}

impl SweptRail {
    /// The length ratio of the rail at `distance` along `normal` to this rail.
    fn scale_at(&self, distance: f64, normal: Vector3) -> f64 {
        1.0 - distance * self.bend.dot(normal) / self.tangent.dot(self.tangent)
    }
}

fn swept_rail(
    admission: admission::EvaluationAdmission<'_, '_>,
    curve: &SolvedCurveGeometry,
    direction: Vector3,
    parameter: f64,
) -> Result<SweptRail, EvaluationFailure<Point3>> {
    let unreached = |failure: EvaluationFailure<()>| failure.map(|()| UNREACHED_POINT);
    let tangent =
        super::curve_derivative(admission, curve, parameter, super::CurveDerivative::First)
            .map_err(unreached)?
            .get();
    let bend = super::curve_derivative(admission, curve, parameter, super::CurveDerivative::Second)
        .map_err(unreached)?
        .get();
    Ok(SweptRail {
        tangent: tangent - super::scale_vector(direction, tangent.dot(direction)),
        bend,
    })
}

/// The point at `u` on the exact intersection of two solved surfaces, seeded by a
/// chart of the same curve.
///
/// # Errors
///
/// Returns `NoValue` for another surface, and where the point is past the
/// border of a surface.
pub fn exact_intersection_point<'surface>(
    admission: admission::EvaluationAdmission<'_, '_>,
    supports: [impl Into<SectionSupport<'surface>>; 2],
    chart: &SmoothChart,
    u: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    let no_value = EvaluationFailure::NoValue;
    let (seed, _) = chart.sample(u);
    let supports = supports.map(|geometry| Support::from_section(admission, geometry.into()));
    admit_point(intersection_point(supports, seed)?.ok_or(no_value)?)
}

/// As [`exact_intersection_point`], for a chart that its source states within
/// `reach` of both surfaces. The point can be that far past the border of a
/// surface, but not off the surface that goes on there.
///
/// # Errors
///
/// Returns `NoValue` for another surface, and where the point is further past
/// the border of a surface.
pub(super) fn exact_intersection_point_within<'surface>(
    admission: admission::EvaluationAdmission<'_, '_>,
    supports: [impl Into<SectionSupport<'surface>>; 2],
    chart: &SmoothChart,
    u: f64,
    reach: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    let (seed, _) = chart.sample(u);
    let supports = supports.map(|geometry| Support::from_section(admission, geometry.into()));
    let point = intersection_point_within(supports, seed, reach)?;
    admit_point(point.ok_or(EvaluationFailure::NoValue)?)
}

/// The point at `u` on the rail of a constant rolling ball where it touches support
/// `side`, seeded by a chart of the rail.
///
/// A blend meets its support tangentially, so the rail is not an intersection that
/// can be solved from the two surfaces. It is the ball's contact point instead.
///
/// # Errors
///
/// Returns `NoValue` for another surface, and where no section exists.
pub fn exact_blend_rail_point<'surface>(
    admission: admission::EvaluationAdmission<'_, '_>,
    supports: [impl Into<SectionSupport<'surface>>; 2],
    side: usize,
    radius: f64,
    chart: &SmoothChart,
    u: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    let no_value = EvaluationFailure::NoValue;
    if side > 1 {
        return Err(no_value);
    }
    let (seed, derivative) = chart.sample(u);
    let mut supports = supports.map(|geometry| Support::from_section(admission, geometry.into()));
    let (foot, normal) = supports[side].foot_and_normal(seed)?.ok_or(no_value)?;
    let arms = [normal.scale(radius), normal.scale(-radius)];
    let start = ball_center_on_supported_side(&mut supports[1 - side], foot, &arms, radius)?
        .ok_or(no_value)?;
    let section = anchored_rolling_ball_section(
        |support, point| supports[support].closest_foot(point),
        start,
        seed,
        Some(side),
        derivative,
        radius,
    )?
    .filter(|section| hold_contacts(&supports, section))
    .ok_or(no_value)?;
    admit_point(*section.contacts.get(side).ok_or(no_value)?)
}

fn hold_contacts(supports: &[Support<'_, '_, '_>; 2], section: &RollingBallSection) -> bool {
    supports
        .iter()
        .zip(section.contacts)
        .all(|(support, contact)| support.holds(contact))
}

fn ball_center_on_supported_side(
    other: &mut Support<'_, '_, '_>,
    foot: Point3,
    arms: &[Vector3],
    radius: f64,
) -> Result<Option<Point3>, EvaluationFailure<Point3>> {
    let mut best: Option<(Point3, f64, Option<Nappe>)> = None;
    for arm in arms {
        let center = offset(foot, &[(1.0, *arm)]);
        let Some((miss, nappe)) = other.touch(center, radius)? else {
            continue;
        };
        if best.is_none_or(|(_, least, _)| miss < least) {
            best = Some((center, miss, nappe));
        }
    }
    Ok(best.map(|(center, _, nappe)| {
        other.nappe = nappe;
        center
    }))
}

/// The point at `u` on the intersection of a constant rolling ball's surface with
/// a solved surface that is not one of its supports, seeded by a chart of the curve.
///
/// # Errors
///
/// Returns `NoValue` for another surface, and where no point exists.
pub fn exact_blend_cap_point<'surface>(
    admission: admission::EvaluationAdmission<'_, '_>,
    supports: [impl Into<SectionSupport<'surface>>; 2],
    radius: f64,
    other: impl Into<SectionSupport<'surface>>,
    chart: &SmoothChart,
    u: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    let no_value = EvaluationFailure::NoValue;
    let (seed, derivative) = chart.sample(u);
    let mut supports = supports.map(|geometry| Support::from_section(admission, geometry.into()));
    let mut other = Support::from_section(admission, other.into());
    let mut point = seed;
    for _ in 0..SECTION_ITERATIONS {
        let (blend_foot, blend_normal) =
            closest_on_blend(&mut supports, radius, point, derivative)?.ok_or(no_value)?;
        let (other_foot, other_normal) = other.foot_and_normal(point)?.ok_or(no_value)?;
        let normals = NormalPair::new([blend_normal, other_normal]);
        let tangent = normals.tangent().ok_or(no_value)?;
        let residuals = [
            difference(point, blend_foot).dot(blend_normal),
            difference(point, other_foot).dot(other_normal),
            difference(point, seed).dot(tangent),
        ];
        let residual_tol =
            SECTION_RESIDUAL.max(section_rounding(&[point, blend_foot, other_foot], 1.0));
        if residuals.iter().all(|value| value.abs() <= residual_tol) {
            return if point.distance(other_foot) <= INTERSECTION_FOOT_DISTANCE {
                admit_point(point)
            } else {
                Err(no_value)
            };
        }
        let changes = residuals.map(|residual| -residual);
        let step = normals
            .step(tangent, changes, INTERSECTION_MIN_DETERMINANT)
            .ok_or(no_value)?;
        point = offset(point, &step);
    }
    Err(no_value)
}

fn closest_on_blend(
    supports: &mut [Support<'_, '_, '_>; 2],
    radius: f64,
    point: Point3,
    direction: Vector3,
) -> Result<Option<(Point3, Vector3)>, EvaluationFailure<Point3>> {
    let mut nearest: Option<(f64, Point3, [Option<Nappe>; 2])> = None;
    let nappes = [0, 1].map(|side| supports[side].nappes(point));
    for [first, second] in nappes[0]
        .clone()
        .flat_map(|first| nappes[1].clone().map(move |second| [first, second]))
    {
        [supports[0].nappe, supports[1].nappe] = [first, second];
        let Some((foot, normal)) = supports[0].foot_and_normal(point)? else {
            continue;
        };
        let height = difference(point, foot).dot(normal);
        let normal = if height < 0.0 {
            normal.scale(-1.0)
        } else {
            normal
        };
        let arms = [normal.scale(radius), normal.scale(-radius)];
        let sides = if height.abs() > SEEDED_MISS * radius {
            &arms[..1]
        } else {
            &arms
        };
        let Some(start) = ball_center_on_supported_side(&mut supports[1], foot, sides, radius)?
        else {
            continue;
        };
        let section = anchored_rolling_ball_section(
            |side, position| supports[side].closest_foot(position),
            start,
            point,
            None,
            direction,
            radius,
        )?
        .filter(|section| hold_contacts(supports, section));
        if let Some(section) = section {
            let miss = (difference(point, section.center).norm() - radius).abs();
            if nearest.is_none_or(|(least, ..)| miss < least) {
                nearest = Some((miss, section.center, [first, second]));
            }
        }
    }
    let Some((_, center, nappes)) = nearest else {
        return Ok(None);
    };
    [supports[0].nappe, supports[1].nappe] = nappes;
    Ok(unit(difference(point, center))
        .map(|outward| (offset(center, &[(radius, outward)]), outward)))
}

/// The point and unit tangent on the intersection of two solved surfaces
/// nearest `seed`, or `None` when the intersection does not converge, is past
/// the border of a surface, or is a contact without one direction.
///
/// On a cone, the intersection is that on the nappe nearest to `beside`, so that
/// a seed past the apex does not lead to the other nappe.
pub fn surface_intersection_point_near<'surface>(
    admission: admission::EvaluationAdmission<'_, '_>,
    supports: [impl Into<SectionSupport<'surface>>; 2],
    seed: Point3,
    beside: Point3,
) -> Result<Option<(Point3, Vector3)>, EvaluationFailure<Point3>> {
    let supports = supports.map(|geometry| {
        let mut support = Support::from_section(admission, geometry.into());
        support.nappe = support.nappe_at(beside);
        support
    });
    Ok(intersection_point_with_tangent(supports, seed)?
        .and_then(|(point, tangent)| tangent.map(|tangent| (point, tangent))))
}

/// Two surfaces of a model under successive intersection solves. Each solve
/// starts its searches from the parameters of the previous one, so that seeds
/// along one curve do not scan the surfaces again.
pub struct SurfaceIntersection<'surface, 'ctx, 'arena> {
    admission: admission::EvaluationAdmission<'ctx, 'arena>,
    operands: [Operand<'surface, 'ctx, 'arena>; 2],
    /// The operand that is a rolling ball and the side of it that rolls on the
    /// other operand, once a point has shown it.
    rail: Option<(usize, usize)>,
    /// Whether a point has shown that the surfaces cross.
    crosses: bool,
}

impl<'surface, 'ctx, 'arena> SurfaceIntersection<'surface, 'ctx, 'arena> {
    /// The pair of `surfaces`. A constant circular blend without a solved
    /// carrier is read as the envelope of its ball; another surface is read as
    /// [`support_geometry`] reads it.
    ///
    /// # Errors
    ///
    /// Returns the admission failure, or `NoValue` for a missing carrier.
    pub fn of_model(
        admission: admission::EvaluationAdmission<'ctx, 'arena>,
        index: &crate::index::ModelIndex<'surface>,
        surfaces: &[SurfaceId; 2],
    ) -> Result<Self, EvaluationFailure<Point3>> {
        let [first, second] = surfaces;
        Ok(Self {
            admission,
            operands: [
                Operand::of_model(admission, index, first)?,
                Operand::of_model(admission, index, second)?,
            ],
            rail: None,
            crosses: false,
        })
    }

    /// Whether one of the surfaces is read as the envelope of a rolling ball.
    #[must_use]
    pub fn has_rolling_ball(&self) -> bool {
        self.operands
            .iter()
            .any(|operand| matches!(operand, Operand::Ball(_)))
    }

    /// The point on both surfaces nearest `seed`: the ball's contact where a ball
    /// rolls on the other surface, and otherwise the intersection. A curve can
    /// run into a point where the surfaces are tangent; that point is on both.
    /// `None` when the solve does not converge.
    ///
    /// # Errors
    ///
    /// Returns the admission failure, or `NoValue` for a support that has no
    /// normal.
    pub fn point_near(
        &mut self,
        seed: Point3,
    ) -> Result<Option<Point3>, EvaluationFailure<Point3>> {
        if let Some((operand, side)) = self.rail {
            return self.rail_contact(operand, side, seed);
        }
        if !self.crosses {
            for (operand, side) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let contact = match self.rail_contact(operand, side, seed) {
                    Err(EvaluationFailure::NoValue | EvaluationFailure::NonFinite(_)) => None,
                    contact => contact?,
                };
                if contact.is_some() {
                    self.rail = Some((operand, side));
                    return Ok(contact);
                }
            }
        }
        let iterations = if self.has_rolling_ball() {
            BALL_INTERSECTION_ITERATIONS
        } else {
            SECTION_ITERATIONS
        };
        let (admission, operands) = (self.admission, &mut self.operands);
        let meeting = meeting_near(
            iterations,
            |side, point| {
                admission.model_step()?;
                operands[side].foot_and_normal(point)
            },
            seed,
            INTERSECTION_FOOT_DISTANCE,
        )?;
        Ok(match meeting {
            Some(Meeting::Crossing(point, _)) => {
                self.crosses = true;
                Some(point)
            }
            Some(Meeting::Contact { point, feet, .. })
                if feet[0].distance(feet[1]) <= SECTION_RESIDUAL =>
            {
                Some(point)
            }
            Some(Meeting::Contact { .. }) | None => None,
        })
    }

    /// The contact on `side` of the ball `operand` in the section that holds
    /// `seed`, where that contact touches the other operand. Two surface records
    /// can state one support, so the geometry decides and not the identity.
    fn rail_contact(
        &mut self,
        operand: usize,
        side: usize,
        seed: Point3,
    ) -> Result<Option<Point3>, EvaluationFailure<Point3>> {
        let [first, second] = &mut self.operands;
        let (ball, other) = if operand == 0 {
            (first, second)
        } else {
            (second, first)
        };
        let Operand::Ball(ball) = ball else {
            return Ok(None);
        };
        self.admission.model_step()?;
        let Some(section) = ball.section_near(seed, Some(side))? else {
            return Ok(None);
        };
        let contact = section.contacts[side];
        let (Some(arm), Some((foot, normal))) = (
            unit(difference(contact, section.center)),
            other.foot_and_normal(contact)?,
        ) else {
            return Ok(None);
        };
        Ok((difference(contact, foot).norm() <= RAIL_DISTANCE
            && normal.cross(arm).norm() <= PARALLEL_SINE)
            .then_some(contact))
    }
}

/// One surface of an intersection solve.
enum Operand<'surface, 'ctx, 'arena> {
    Surface(Box<Support<'surface, 'ctx, 'arena>>),
    Ball(Box<RollingBall<'surface, 'ctx, 'arena>>),
}

impl<'surface, 'ctx, 'arena> Operand<'surface, 'ctx, 'arena> {
    fn of_model(
        admission: admission::EvaluationAdmission<'ctx, 'arena>,
        index: &crate::index::ModelIndex<'surface>,
        surface: &SurfaceId,
    ) -> Result<Self, EvaluationFailure<Point3>> {
        let support = |surface: &SurfaceId| {
            support_geometry(admission, index, surface)
                .map(|geometry| Support::from_section(admission, geometry))
        };
        Ok(match constant_blend(admission, index, surface)? {
            Some(([first, second], radius)) => Self::Ball(Box::new(RollingBall {
                supports: [support(first)?, support(second)?],
                radius,
                starts: [None; 3],
            })),
            None => Self::Surface(Box::new(support(surface)?)),
        })
    }

    fn foot_and_normal(
        &mut self,
        point: Point3,
    ) -> Result<Option<(Point3, Vector3)>, EvaluationFailure<Point3>> {
        match self {
            Self::Surface(support) => support.foot_and_normal(point),
            Self::Ball(ball) => {
                let Some(section) = ball.section_near(point, None)? else {
                    return Ok(None);
                };
                Ok(unit(difference(point, section.center))
                    .map(|outward| (offset(section.center, &[(ball.radius, outward)]), outward)))
            }
        }
    }
}

/// A ball of constant radius that rolls on two supports.
struct RollingBall<'surface, 'ctx, 'arena> {
    supports: [Support<'surface, 'ctx, 'arena>; 2],
    radius: f64,
    /// The sides of the supports that last fitted a point clearly best, as an
    /// index of the starts of [`RollingBall::start_at`], for each anchor and for
    /// no anchor.
    starts: [Option<usize>; 3],
}

/// The search parameters of the two supports of a ball.
type SupportParameters = [Option<[f64; 2]>; 2];

/// A section solved for one pair of support sides.
struct BallFit {
    /// Distance of the point from the section's contact or from its ball.
    miss: f64,
    section: RollingBallSection,
    parameters: SupportParameters,
}

impl RollingBall<'_, '_, '_> {
    /// The section whose plane holds `point`, or holds it through the contact
    /// on the support `anchor`. The pair of support sides that last fitted a
    /// point clearly best is tried first. Where it does not fit `point`, the
    /// solve tries every pair and takes the section that passes nearest `point`,
    /// and keeps the last pair where no other pair is clearly nearer. Balls on
    /// both sides of a support touch at its contact, so a point there does not
    /// settle the side.
    fn section_near(
        &mut self,
        point: Point3,
        anchor: Option<usize>,
    ) -> Result<Option<RollingBallSection>, EvaluationFailure<Point3>> {
        let mode = anchor.unwrap_or(2);
        let margin = BALL_SIDE_MARGIN * self.radius;
        let entry = self.parameters();
        let mut fits: [Option<BallFit>; BALL_STARTS] = [const { None }; BALL_STARTS];
        let hint = self.starts[mode];
        if let Some(start) = hint {
            let fit = self.fit_from(start, point, anchor)?;
            if let Some(fit) = fit {
                if fit.miss <= margin {
                    return Ok(Some(fit.section));
                }
                fits[start] = Some(fit);
            }
        }
        for support in &mut self.supports {
            support.nappe = support.nappe.or_else(|| support.nappe_at(point));
        }
        let mut runner_up = f64::INFINITY;
        let mut best: Option<(usize, f64)> = None;
        for (start, fit) in fits.iter_mut().enumerate() {
            if hint != Some(start) {
                self.set_parameters(entry);
                *fit = self.fit_from(start, point, anchor)?;
            }
            let Some(miss) = fit.as_ref().map(|fit| fit.miss) else {
                continue;
            };
            match best {
                Some((_, nearest)) if miss >= nearest => runner_up = runner_up.min(miss),
                previous => {
                    runner_up = previous.map_or(f64::INFINITY, |(_, nearest)| nearest);
                    best = Some((start, miss));
                }
            }
        }
        let Some((nearest, miss)) = best else {
            self.set_parameters(entry);
            return Ok(None);
        };
        if miss <= margin && runner_up.is_finite() && runner_up - miss > margin {
            self.starts[mode] = Some(nearest);
        }
        let kept = self.starts[mode]
            .filter(|start| {
                fits[*start]
                    .as_ref()
                    .is_some_and(|fit| fit.miss <= miss + margin)
            })
            .unwrap_or(nearest);
        Ok(fits[kept].take().map(|fit| {
            self.set_parameters(fit.parameters);
            fit.section
        }))
    }

    /// The section solved from `start`, or `None` where that pair of support
    /// sides has none.
    fn fit_from(
        &mut self,
        start: usize,
        point: Point3,
        anchor: Option<usize>,
    ) -> Result<Option<BallFit>, EvaluationFailure<Point3>> {
        let section = match self.section_from(start, point, anchor) {
            Err(EvaluationFailure::NoValue | EvaluationFailure::NonFinite(_)) => None,
            section => section?,
        };
        Ok(section.map(|section| BallFit {
            miss: match anchor {
                Some(side) => difference(section.contacts[side], point).norm(),
                None => (difference(point, section.center).norm() - self.radius).abs(),
            },
            section,
            parameters: self.parameters(),
        }))
    }

    fn parameters(&self) -> SupportParameters {
        self.supports.each_ref().map(|support| support.parameters)
    }

    fn set_parameters(&mut self, parameters: SupportParameters) {
        for (support, parameters) in self.supports.iter_mut().zip(parameters) {
            support.parameters = parameters;
        }
    }

    fn section_from(
        &mut self,
        start: usize,
        point: Point3,
        anchor: Option<usize>,
    ) -> Result<Option<RollingBallSection>, EvaluationFailure<Point3>> {
        let Some(center) = self.start_at(start, point, anchor)? else {
            return Ok(None);
        };
        let [first, second] = &mut self.supports;
        let (Some(first_foot), Some(second_foot)) =
            (first.closest_foot(center)?, second.closest_foot(center)?)
        else {
            return Ok(None);
        };
        // Parallel arms leave the section plane undefined.
        let Some(tangent) = NormalPair::from_contacts(center, [first_foot, second_foot])
            .map(|(normals, _)| normals.cross())
            .filter(|cross| cross.norm() > PARALLEL_SINE)
        else {
            return Ok(None);
        };
        Ok(anchored_rolling_ball_section(
            |side, position| {
                let support = &mut self.supports[side];
                support.admission.model_step()?;
                support.closest_foot(position)
            },
            center,
            point,
            anchor,
            tangent,
            self.radius,
        )?
        .filter(|section| hold_contacts(&self.supports, section)))
    }

    /// The first estimate of the ball center near `point`. Bit 0 and bit 1 of
    /// `start` select the side of each support. With an anchor or an edge
    /// support, one surface places the ball and bit 0 selects its side.
    fn start_at(
        &mut self,
        start: usize,
        point: Point3,
        anchor: Option<usize>,
    ) -> Result<Option<Point3>, EvaluationFailure<Point3>> {
        let reach = |bit: usize| {
            if start & bit == 0 {
                self.radius
            } else {
                -self.radius
            }
        };
        let [first_reach, second_reach] = [reach(1), reach(2)];
        let placing = anchor.or_else(|| {
            self.supports
                .iter()
                .position(|support| support.edge.is_some())
                .map(|edge| 1 - edge)
        });
        if let Some(side) = placing {
            if start & 2 != 0 {
                return Ok(None);
            }
            return Ok(self.supports[side]
                .foot_and_normal(point)?
                .map(|(foot, normal)| offset(foot, &[(first_reach, normal)])));
        }
        let [first, second] = &mut self.supports;
        let (Some((first_foot, first_normal)), Some((second_foot, second_normal))) = (
            first.foot_and_normal(point)?,
            second.foot_and_normal(point)?,
        ) else {
            return Ok(None);
        };
        // The center lies one radius from the tangent plane at each foot, in the
        // plane through the point that both normals span.
        let cosine = first_normal.dot(second_normal);
        let determinant = 1.0 - cosine * cosine;
        if determinant < SECTION_MIN_DETERMINANT {
            return Ok(None);
        }
        let first_lift = first_reach - difference(point, first_foot).dot(first_normal);
        let second_lift = second_reach - difference(point, second_foot).dot(second_normal);
        Ok(Some(offset(
            point,
            &[
                (
                    (first_lift - cosine * second_lift) / determinant,
                    first_normal,
                ),
                (
                    (second_lift - cosine * first_lift) / determinant,
                    second_normal,
                ),
            ],
        )))
    }
}

/// The supports and the radius of the constant circular blend that `surface`
/// states without a solved carrier. A blend of zero radius is an edge.
fn constant_blend<'ir>(
    admission: admission::EvaluationAdmission<'_, '_>,
    index: &crate::index::ModelIndex<'ir>,
    surface: &SurfaceId,
) -> Result<Option<([&'ir SurfaceId; 2], f64)>, EvaluationFailure<Point3>> {
    let solved = index
        .surfaces(surface.as_str(), admission)
        .map_err(EvaluationFailure::from)?
        .is_some_and(|owner| owner.geometry.solved().is_some());
    let procedural = index
        .procedural_surface_for_surface(surface.as_str(), admission)
        .map_err(EvaluationFailure::from)?;
    let Some(crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Blend(payload)) =
        procedural.map(crate::geometry::ProceduralSurface::definition)
    else {
        return Ok(None);
    };
    let (Some(radius), [Some(first), Some(second)]) =
        (constant_radius(payload), payload.supports())
    else {
        return Ok(None);
    };
    Ok(
        (!solved && radius > 0.0 && *payload.cross_section() == BlendCrossSection::Circular)
            .then_some(([&first.surface, &second.surface], radius)),
    )
}

fn intersection_point(
    supports: [Support<'_, '_, '_>; 2],
    seed: Point3,
) -> Result<Option<Point3>, EvaluationFailure<Point3>> {
    Ok(intersection_point_with_tangent(supports, seed)?.map(|(point, _)| point))
}

/// The point where two surfaces meet or touch nearest `seed`, up to `reach` past
/// their borders.
fn intersection_point_within(
    mut supports: [Support<'_, '_, '_>; 2],
    seed: Point3,
    reach: f64,
) -> Result<Option<Point3>, EvaluationFailure<Point3>> {
    let foot = |side: usize, point| supports[side].foot_and_normal(point);
    Ok(meeting_near(SECTION_ITERATIONS, foot, seed, reach)?
        .map(|(Meeting::Crossing(point, _) | Meeting::Contact { point, .. })| point))
}

fn intersection_point_with_tangent(
    mut supports: [Support<'_, '_, '_>; 2],
    seed: Point3,
) -> Result<Option<(Point3, Option<Vector3>)>, EvaluationFailure<Point3>> {
    let foot = |side: usize, point| supports[side].foot_and_normal(point);
    Ok(
        match meeting_near(SECTION_ITERATIONS, foot, seed, INTERSECTION_FOOT_DISTANCE)? {
            Some(Meeting::Crossing(point, tangent)) => Some((point, Some(tangent))),
            Some(Meeting::Contact {
                point,
                feet,
                normal,
            }) => {
                let tangent = contact_tangent(&supports, feet, normal)?;
                let on_both = tangent.is_some() || feet[0].distance(feet[1]) <= SECTION_RESIDUAL;
                on_both.then_some((point, tangent))
            }
            None => None,
        },
    )
}

enum Meeting {
    /// A point on both surfaces and the unit tangent of their intersection.
    Crossing(Point3, Vector3),
    /// The middle between two feet with one normal, not further apart than
    /// [`CONTACT_GAP`]. Only along the surfaces can they be further apart, where
    /// the search allows it.
    Contact {
        point: Point3,
        feet: [Point3; 2],
        normal: Vector3,
    },
}

/// Where two surfaces meet nearest `seed`, within `iterations` steps. `foot`
/// gives the closest point and the unit normal of one of the surfaces. The
/// place can be up to `reach` past the border of a surface. A contact has that
/// room only where `reach` is longer than [`INTERSECTION_FOOT_DISTANCE`].
fn meeting_near(
    iterations: usize,
    mut foot: impl FnMut(usize, Point3) -> Result<Option<(Point3, Vector3)>, EvaluationFailure<Point3>>,
    seed: Point3,
    reach: f64,
) -> Result<Option<Meeting>, EvaluationFailure<Point3>> {
    let contact_reach = if reach > INTERSECTION_FOOT_DISTANCE {
        reach
    } else {
        CONTACT_GAP
    };
    let mut point = seed;
    let mut last_gap = f64::INFINITY;
    for _ in 0..iterations {
        let (Some((first, first_normal)), Some((second, second_normal))) =
            (foot(0, point)?, foot(1, point)?)
        else {
            return Ok(None);
        };
        let normals = NormalPair::new([first_normal, second_normal]);
        let Some(tangent) = normals
            .tangent()
            .filter(|_| normals.cross().norm() >= INTERSECTION_MIN_DETERMINANT)
        else {
            let gap = first.distance(second);
            point = offset(first, &[(0.5, difference(second, first))]);
            let across = difference(second, first).dot(first_normal).abs();
            if across <= CONTACT_GAP && gap <= contact_reach {
                return Ok(Some(Meeting::Contact {
                    point,
                    feet: [first, second],
                    normal: first_normal,
                }));
            }
            if gap > 0.5 * last_gap {
                return Ok(super::normal_pair::alternate_projection(
                    seed,
                    iterations,
                    Some(contact_reach),
                    |second| SECTION_RESIDUAL.max(section_rounding(&[second], 1.0)),
                    &mut foot,
                )?
                .and_then(|[(first, first_normal), (second, _)]| {
                    let mid = offset(first, &[(0.5, difference(second, first))]);
                    let across = difference(second, first).dot(first_normal).abs();
                    (across <= CONTACT_GAP
                        && first.distance(second) <= contact_reach
                        && mid.distance(seed) <= contact_reach)
                        .then_some(Meeting::Contact {
                            point: mid,
                            feet: [first, second],
                            normal: first_normal,
                        })
                }));
            }
            last_gap = gap;
            continue;
        };
        let residuals = [
            difference(point, first).dot(first_normal),
            difference(point, second).dot(second_normal),
            difference(point, seed).dot(tangent),
        ];
        let residual_tol = SECTION_RESIDUAL.max(section_rounding(&[point, first, second], 1.0));
        if residuals.iter().all(|value| value.abs() <= residual_tol) {
            let on_both = point.distance(first) <= reach && point.distance(second) <= reach;
            return Ok(on_both.then_some(Meeting::Crossing(point, tangent)));
        }
        let changes = residuals.map(|residual| -residual);
        let Some(step) = normals.step(tangent, changes, INTERSECTION_MIN_DETERMINANT) else {
            return Ok(None);
        };
        point = offset(point, &step);
    }
    Ok(None)
}

/// The direction in which two surfaces that touch at `feet` stay in contact:
/// the one without relative curvature. `None` where the surfaces touch at one
/// point, cross, or coincide.
fn contact_tangent(
    supports: &[Support<'_, '_, '_>; 2],
    feet: [Point3; 2],
    normal: Vector3,
) -> Result<Option<Vector3>, EvaluationFailure<Point3>> {
    let (Some(first), Some(second)) =
        (supports[0].bend_at(feet[0])?, supports[1].bend_at(feet[1])?)
    else {
        return Ok(None);
    };
    let Some(along) = unit(first.first[0]) else {
        return Ok(None);
    };
    let axes = [along, normal.cross(along)];
    let (Some(first), Some(second)) = (first.form(normal, axes), second.form(normal, axes)) else {
        return Ok(None);
    };
    let [aa, ab, bb] = [0, 1, 2].map(|term| first[term] - second[term]);
    let (mean, half) = (0.5 * (aa + bb), 0.5 * (aa - bb));
    let spread = half.portable_hypot(ab);
    let (largest, least) = (mean.abs() + spread, (mean.abs() - spread).abs());
    if !(largest > CONTACT_LEAST_CURVATURE && least <= CONTACT_LINE_RATIO * largest) {
        return Ok(None);
    }
    let bent = 0.5 * ab.portable_atan2(half);
    let straight = if mean > 0.0 {
        bent + std::f64::consts::FRAC_PI_2
    } else {
        bent
    };
    let (sine, cosine) = straight.portable_sin_cos();
    Ok(Some(axes[0].scale(cosine) + axes[1].scale(sine)))
}

type SpineDomain = ([f64; 2], bool, bool);

fn spine_domain(
    admission: admission::EvaluationAdmission<'_, '_>,
    index: &crate::index::ModelIndex<'_>,
    spine: &CurveId,
) -> Result<Option<SpineDomain>, EvaluationFailure<Point3>> {
    let curve = index
        .curves(spine.as_str(), admission)
        .map_err(EvaluationFailure::from)?
        .ok_or(EvaluationFailure::NoValue)?;
    Ok(match curve.geometry.solved() {
        Some(solved @ (SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_))) => solved
            .closed_traversal_range()
            .map(|domain| (domain.endpoints(), true, true)),
        Some(solved @ SolvedCurveGeometry::Nurbs(_)) => match solved.closed_traversal_range() {
            Some(domain) => {
                let domain = domain.endpoints();
                Some((domain, false, spine_closes(admission, solved, domain)?))
            }
            None => None,
        },
        _ => None,
    })
}

fn spine_closes(
    admission: admission::EvaluationAdmission<'_, '_>,
    spine: &SolvedCurveGeometry,
    domain: [f64; 2],
) -> Result<bool, EvaluationFailure<Point3>> {
    let closure = closure(admission, spine, domain)?;
    Ok(closure.is_some_and(|(start, gap)| closes_within_rounding(start.get(), gap)))
}

fn spine_parameter(
    admission: admission::EvaluationAdmission<'_, '_>,
    index: &crate::index::ModelIndex<'_>,
    seeds: &SpineSeeds<'_>,
    domain: [f64; 2],
    point: Point3,
) -> Result<Option<f64>, EvaluationFailure<Point3>> {
    let plane_distance = |u: f64| -> Result<(f64, f64), EvaluationFailure<Point3>> {
        let (seed, tangent) = seeds.seed_at(admission, index, u)?;
        let arm = difference(point, seed);
        let tangent = unit(tangent).ok_or(EvaluationFailure::NoValue)?;
        Ok((arm.dot(tangent), arm.norm()))
    };
    let at = |step: usize| {
        let fraction = f64_from_index(step).unwrap_or(f64::NAN)
            / f64_from_index(SPINE_SEARCH_STEPS).unwrap_or(f64::NAN);
        domain[0] + (domain[1] - domain[0]) * fraction
    };
    let mut best: Option<(f64, f64)> = None;
    let (mut before, _) = plane_distance(at(0))?;
    for step in 0..SPINE_SEARCH_STEPS {
        let (mut low, mut high) = (at(step), at(step + 1));
        let (after, _) = plane_distance(high)?;
        if before == 0.0 || before.signum() != after.signum() {
            let mut low_value = before;
            for _ in 0..SPINE_BISECTIONS {
                let middle = 0.5 * (low + high);
                let (value, _) = plane_distance(middle)?;
                if low_value.signum() == value.signum() {
                    low = middle;
                    low_value = value;
                } else {
                    high = middle;
                }
            }
            let u = 0.5 * (low + high);
            let (_, distance) = plane_distance(u)?;
            if best.is_none_or(|(_, nearest)| distance < nearest) {
                best = Some((u, distance));
            }
        }
        before = after;
    }
    if let Some((u, _)) = best {
        return Ok(Some(u));
    }
    let reach = (domain[1] - domain[0]) * SPINE_END_REACH;
    let mut past: Option<(f64, f64)> = None;
    for (end, direction) in [(domain[0], -1.0), (domain[1], 1.0)] {
        let (_, tangent) = seeds.seed_at(admission, index, end)?;
        let (along, distance) = plane_distance(end)?;
        let beyond = along * direction / tangent.norm();
        if beyond > 0.0 && beyond <= reach && past.is_none_or(|(_, nearest)| distance < nearest) {
            past = Some((end + beyond * direction, distance));
        }
    }
    Ok(past.map(|(u, _)| u))
}

fn section_parameter(section: RollingBallSection, point: Point3) -> Option<f64> {
    let first = difference(section.contacts[0], section.center);
    let second = difference(section.contacts[1], section.center);
    let arm = difference(point, section.center);
    let normal = first.cross(second);
    let axis = unit(normal)?;
    let sweep = normal.norm().portable_atan2(first.dot(second));
    let angle = axis.dot(first.cross(arm)).portable_atan2(first.dot(arm));
    (sweep > 0.0).then(|| section_turn(angle, sweep, 0.5))
}

fn unwrapped(parameters: &[f64], period: f64) -> Vec<f64> {
    let mut sorted = parameters.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mut start = sorted.first().copied().unwrap_or(0.0);
    let mut widest = sorted
        .first()
        .zip(sorted.last())
        .map_or(0.0, |(first, last)| first + period - last);
    for pair in sorted.windows(2) {
        if pair[1] - pair[0] > widest {
            widest = pair[1] - pair[0];
            start = pair[1];
        }
    }
    parameters
        .iter()
        .map(|parameter| {
            if *parameter < start {
                parameter + period
            } else {
                *parameter
            }
        })
        .collect()
}

fn padded_range(values: &[f64]) -> Option<[f64; 2]> {
    let low = values.iter().copied().reduce(f64::min)?;
    let high = values.iter().copied().reduce(f64::max)?;
    let pad = DOMAIN_PADDING * (high - low);
    (pad > 0.0).then_some([low - pad, high + pad])
}

/// What a rolling ball touches on one side. A blend of zero radius has collapsed onto its spine,
/// so a ball that uses it as a support passes through that curve: a cliff-edge blend.
#[derive(Clone, Copy)]
pub enum SectionSupport<'ir> {
    /// A solved carrier.
    Surface(&'ir SurfaceGeometry),
    /// A collapsed zero-radius blend.
    Edge(&'ir SolvedCurveGeometry),
    /// A cache-free sweep, optionally displaced along its oriented normal.
    Sweep {
        /// The owning surface carrier.
        geometry: &'ir SurfaceGeometry,
        /// The directrix.
        curve: &'ir SolvedCurveGeometry,
        /// The unit sweep direction.
        direction: Vector3,
        /// Signed normal displacement.
        distance: f64,
    },
}

/// Resolve a rolling-ball support, including an uncached linear sweep or its offset.
///
/// # Errors
/// Returns the admission failure or `NoValue` for a missing carrier.
pub fn support_geometry<'ir>(
    admission: admission::EvaluationAdmission<'_, '_>,
    index: &crate::index::ModelIndex<'ir>,
    surface: &SurfaceId,
) -> Result<SectionSupport<'ir>, EvaluationFailure<Point3>> {
    let procedural = index
        .procedural_surface_for_surface(surface.as_str(), admission)
        .map_err(EvaluationFailure::from)?;
    if let Some(crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Blend(payload)) =
        procedural.map(crate::geometry::ProceduralSurface::definition)
    {
        if let (BlendRadiusLaw::Constant { signed_radius }, Some(spine)) =
            (payload.radius(), payload.spine())
        {
            if signed_radius.get() == 0.0 {
                let curve = index
                    .curves(spine.as_str(), admission)
                    .map_err(EvaluationFailure::from)?
                    .ok_or(EvaluationFailure::NoValue)?;
                return curve
                    .geometry
                    .solved()
                    .map(SectionSupport::Edge)
                    .ok_or(EvaluationFailure::NoValue);
            }
        }
    }
    let owner = index
        .surfaces(surface.as_str(), admission)
        .map_err(EvaluationFailure::from)?
        .ok_or(EvaluationFailure::NoValue)?;
    if owner.geometry.solved().is_none() {
        if let Some(SweptSurface {
            directrix,
            motion: SweepMotion::Line(direction),
            offset: distance,
        }) = SweptSurface::of(index, surface)
        {
            let curve = index
                .curves(directrix.as_str(), admission)
                .map_err(EvaluationFailure::from)?
                .and_then(|curve| curve.geometry.solved())
                .ok_or(EvaluationFailure::NoValue)?;
            return Ok(SectionSupport::Sweep {
                geometry: &owner.geometry,
                curve,
                direction: unit(direction).ok_or(EvaluationFailure::NoValue)?,
                distance,
            });
        }
    }
    index
        .surfaces(surface.as_str(), admission)
        .map_err(EvaluationFailure::from)?
        .map(|surface| SectionSupport::Surface(&surface.geometry))
        .ok_or(EvaluationFailure::NoValue)
}

impl<'a> From<&'a SurfaceGeometry> for SectionSupport<'a> {
    fn from(geometry: &'a SurfaceGeometry) -> Self {
        Self::Surface(geometry)
    }
}

fn sweep_foot(
    admission: admission::EvaluationAdmission<'_, '_>,
    curve: &SolvedCurveGeometry,
    direction: Vector3,
    point: Point3,
    previous: Option<f64>,
) -> Result<Option<(Point3, Vector3, f64)>, EvaluationFailure<Point3>> {
    let Some(direction) = unit(direction) else {
        return Ok(None);
    };
    let project = |v: Vector3| v - super::scale_vector(direction, v.dot(direction));
    let parameter = match curve {
        SolvedCurveGeometry::Line(line) => {
            let tangent = project(*line.direction().as_raw());
            if tangent.dot(tangent) == 0.0 {
                return Ok(None);
            }
            project(difference(point, line.origin().get())).dot(tangent) / tangent.dot(tangent)
        }
        SolvedCurveGeometry::Circle(circle)
            if circle.frame().axis().as_raw().cross(direction).norm() == 0.0 =>
        {
            let radial = project(difference(point, circle.center().get()));
            if radial.norm() <= SECTION_RESIDUAL {
                return Ok(None);
            }
            radial
                .dot(
                    circle
                        .frame()
                        .axis()
                        .as_raw()
                        .cross(*circle.frame().reference().as_raw()),
                )
                .portable_atan2(radial.dot(*circle.frame().reference().as_raw()))
        }
        SolvedCurveGeometry::Nurbs(_) | SolvedCurveGeometry::Circle(_) => {
            let (domain, closed) = match curve {
                SolvedCurveGeometry::Nurbs(nurbs) => {
                    let domain = crate::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
                        .ok_or(EvaluationFailure::NoValue)?
                        .endpoints();
                    let closed = nurbs.periodic() || spine_closes(admission, curve, domain)?;
                    (domain, closed)
                }
                _ => (
                    curve
                        .closed_traversal_range()
                        .ok_or(EvaluationFailure::NoValue)?
                        .endpoints(),
                    true,
                ),
            };
            let interval =
                ParameterInterval::new(domain).map_err(|_| EvaluationFailure::NoValue)?;
            let along = FootAxis::over(interval, closed);
            let descended = match previous {
                Some(start) => {
                    descend_to_sweep_foot(admission, curve, direction, point, along, start)?
                }
                None => None,
            };
            if let Some(parameter) = descended {
                parameter
            } else {
                let mut start = domain[0];
                let mut best = f64::INFINITY;
                let steps = f64_from_index(SPINE_SEARCH_STEPS).ok_or(EvaluationFailure::NoValue)?;
                for i in 0..=SPINE_SEARCH_STEPS {
                    let step = f64_from_index(i).ok_or(EvaluationFailure::NoValue)?;
                    let u = domain[0] + (domain[1] - domain[0]) * step / steps;
                    let p = super::decode::curve_point(admission, curve, u)?.get();
                    let d = project(difference(p, point)).norm();
                    if d < best {
                        best = d;
                        start = u;
                    }
                }
                let Some(parameter) =
                    descend_to_sweep_foot(admission, curve, direction, point, along, start)?
                else {
                    return Ok(None);
                };
                parameter
            }
        }
        _ => return Ok(None),
    };
    let p = super::decode::curve_point(admission, curve, parameter)?.get();
    let tangent = super::curve_derivative(
        admission,
        curve,
        parameter,
        crate::eval::CurveDerivative::First,
    )
    .map_err(|failure| failure.map(|()| UNREACHED_POINT))?
    .get();
    Ok(unit(tangent.cross(direction)).map(|normal| {
        (
            offset(p, &[(difference(point, p).dot(direction), direction)]),
            normal,
            parameter,
        )
    }))
}

fn descend_to_sweep_foot(
    admission: admission::EvaluationAdmission<'_, '_>,
    curve: &SolvedCurveGeometry,
    direction: Vector3,
    point: Point3,
    along: FootAxis,
    start: f64,
) -> Result<Option<f64>, EvaluationFailure<Point3>> {
    let arm = |parameter: f64| -> Result<Vector3, EvaluationFailure<Point3>> {
        let place = super::decode::curve_point(admission, curve, parameter)?;
        Ok(difference(point, place.get()))
    };
    let bend = |parameter: f64| {
        super::curve_derivative(
            admission,
            curve,
            parameter,
            crate::eval::CurveDerivative::Second,
        )
        .map_err(|failure| failure.map(|()| UNREACHED_POINT))
    };
    let (Some(direction), Some(start), Some(moved)) = (
        FiniteVector3::new(direction),
        FiniteReal::new(start),
        FiniteReal::new(arm(start)?.dot(direction)),
    ) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes: [along, FootAxis::Free],
        steps: NURBS_ITERATIONS,
        trials: 16,
        reach: 0.0,
    };
    let foot = surface_foot(&search, point, [start, moved], |[along, moved], _| {
        let place = super::decode::curve_point(admission, curve, along.get())?.get();
        let tangent = super::curve_derivative(
            admission,
            curve,
            along.get(),
            crate::eval::CurveDerivative::First,
        )
        .map_err(|failure| failure.map(|()| UNREACHED_POINT))?;
        let bend = bend(along.get())?;
        let place = place.translated(direction.get(), moved.get());
        Ok::<_, EvaluationFailure<Point3>>(FinitePoint3::new(place).map(|point| SecondOrderJet {
            point,
            partials: Some([tangent, direction]),
            second: Some([bend, FiniteVector3::ZERO, FiniteVector3::ZERO]),
            noise: 0.0,
        }))
    })?;
    let Some((foot, [tangent, _])) = foot.and_then(|foot| Some((foot, foot.partials?))) else {
        return Ok(None);
    };
    let project = |v: Vector3| v - super::scale_vector(direction.get(), v.dot(direction.get()));
    let parameter = foot.parameters[0].get();
    let (arm, tangent) = (project(arm(parameter)?), project(tangent.get()));
    let curvature = tangent.dot(tangent) - arm.dot(project(bend(parameter)?.get()));
    Ok(
        (arm.dot(tangent).abs() <= SECTION_RESIDUAL * tangent.norm() && curvature > 0.0)
            .then_some(parameter),
    )
}

fn closest_on_edge(edge: &SolvedCurveGeometry, point: Point3) -> Option<Point3> {
    match edge {
        SolvedCurveGeometry::Line(line) => {
            let origin = line.origin().get();
            let direction = *line.direction().as_raw();
            Some(offset(
                origin,
                &[(difference(point, origin).dot(direction), direction)],
            ))
        }
        SolvedCurveGeometry::Circle(circle) => {
            let center = circle.center().get();
            let axis = *circle.frame().axis().as_raw();
            let (_, radial) = axial_parts(point, center, axis)?;
            Some(offset(center, &[(circle.radius().get(), radial)]))
        }
        _ => None,
    }
}

type SupportedSection<'surface, 'ctx, 'arena> =
    (RollingBallSection, [Support<'surface, 'ctx, 'arena>; 2]);

fn edge_bend(edge: &SolvedCurveGeometry, contact: Point3) -> Option<[Vector3; 2]> {
    match edge {
        SolvedCurveGeometry::Line(line) => {
            Some([*line.direction().as_raw(), Vector3::new(0.0, 0.0, 0.0)])
        }
        SolvedCurveGeometry::Circle(circle) => {
            let radial = difference(contact, circle.center().get());
            let tangent = circle.frame().axis().as_raw().cross(radial);
            Some([tangent, radial.scale(-1.0)])
        }
        _ => None,
    }
}

fn supported_section<'surface, 'ctx, 'arena>(
    admission: admission::EvaluationAdmission<'ctx, 'arena>,
    supports: [SectionSupport<'surface>; 2],
    seed: Point3,
    tangent: Vector3,
    radius: f64,
) -> Result<Option<SupportedSection<'surface, 'ctx, 'arena>>, EvaluationFailure<Point3>> {
    let mut supports = supports.map(|support| Support::from_section(admission, support));
    for support in &mut supports {
        if support.nappe_at(seed).is_some() {
            support.nappe = support.touch(seed, radius)?.and_then(|(_, nappe)| nappe);
        }
    }
    let section = rolling_ball_section(
        |side, point| supports[side].closest_foot(point),
        seed,
        tangent,
        radius,
    )?;
    Ok(section
        .filter(|section| hold_contacts(&supports, section))
        .map(|section| (section, supports)))
}

/// The closest point on a NURBS surface and its parameters, from `start` or
/// from the nearest control point.
#[cfg(test)]
fn closest_nurbs_point(
    admission: admission::EvaluationAdmission<'_, '_>,
    geometry: &SurfaceGeometry,
    nurbs: &NurbsSurface,
    point: Point3,
    start: Option<[f64; 2]>,
) -> Result<Option<(Point3, [f64; 2])>, EvaluationFailure<Point3>> {
    Ok(closest_nurbs_foot(admission, geometry, nurbs, point, start)?.map(|(p, uv, _)| (p, uv)))
}

/// The closest point on a NURBS surface, its parameters, and the first partial
/// derivatives already computed at that point.
fn closest_nurbs_foot(
    admission: admission::EvaluationAdmission<'_, '_>,
    geometry: &SurfaceGeometry,
    nurbs: &NurbsSurface,
    point: Point3,
    start: Option<[f64; 2]>,
) -> Result<Option<(Point3, [f64; 2], Option<[FiniteVector3; 2]>)>, EvaluationFailure<Point3>> {
    let nearest_pole = || nurbs.nearest_pole_parameters(point).map(|at| [at.u, at.v]);
    let (Some(axes), Some([Some(u), Some(v)])) = (
        FootAxis::over_nurbs(nurbs),
        start
            .or_else(nearest_pole)
            .map(|at| at.map(FiniteReal::new)),
    ) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes,
        steps: NURBS_ITERATIONS,
        trials: 16,
        reach: 0.0,
    };
    let foot = surface_foot(&search, point, [u, v], |[u, v], _| {
        let jet = match super::decode::Scratch::evaluate_solved(
            admission,
            geometry.solved(),
            |scratch, geometry| super::surface_jet_solved(scratch, geometry, u.get(), v.get()),
        ) {
            Ok(jet) => jet,
            Err(EvaluationFailure::NoValue | EvaluationFailure::NonFinite(_)) => return Ok(None),
            Err(failure) => return Err(failure),
        };
        Ok(Some(SecondOrderJet {
            point: jet.point,
            partials: present(jet.first)?,
            second: present(jet.second)?,
            noise: 0.0,
        }))
    })?;
    Ok(foot.filter(|foot| foot.settled).map(|foot| {
        (
            foot.point.get(),
            foot.parameters.map(FiniteReal::get),
            foot.partials,
        )
    }))
}

fn present<T>(
    partials: Result<T, EvaluationFailure<()>>,
) -> Result<Option<T>, EvaluationFailure<Point3>> {
    match partials {
        Ok(partials) => Ok(Some(partials)),
        Err(EvaluationFailure::NoValue | EvaluationFailure::NonFinite(())) => Ok(None),
        Err(failure) => Err(failure.map(|()| UNREACHED_POINT)),
    }
}

enum SpineSeeds<'a> {
    Chart(SmoothChart),
    Curve(&'a CurveId),
}

impl<'a> SpineSeeds<'a> {
    fn from_spine(
        admission: admission::EvaluationAdmission<'_, '_>,
        index: &crate::index::ModelIndex<'_>,
        spine: &'a CurveId,
    ) -> Result<Self, EvaluationFailure<Point3>> {
        let curve = index
            .curves(spine.as_str(), admission)
            .map_err(EvaluationFailure::from)?
            .ok_or(EvaluationFailure::NoValue)?;
        match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) if nurbs.degree() == 1 => {
                SmoothChart::of(nurbs)
                    .map(Self::Chart)
                    .ok_or(EvaluationFailure::NoValue)
            }
            _ => Ok(Self::Curve(spine)),
        }
    }

    fn seed_at(
        &self,
        admission: admission::EvaluationAdmission<'_, '_>,
        index: &crate::index::ModelIndex<'_>,
        u: f64,
    ) -> Result<(Point3, Vector3), EvaluationFailure<Point3>> {
        match self {
            Self::Chart(chart) => Ok(chart.sample(u)),
            Self::Curve(spine) => {
                let curve = index
                    .curves(spine.as_str(), admission)
                    .map_err(EvaluationFailure::from)?;
                let u = match curve.and_then(|curve| curve.geometry.solved()) {
                    Some(curve) => parameter_in_closed_turn(admission, curve, u)?,
                    None => u,
                };
                let differential =
                    model_curve_differential_by_id_inner(admission, index, spine, u)?;
                let tangent = differential
                    .tangent
                    .map_err(|failure| failure.map(|()| UNREACHED_POINT))?;
                Ok((differential.point.get(), tangent.get()))
            }
        }
    }
}

/// The natural cubic spline through the nodes of a degree-one chart. Its
/// continuous curvature keeps a solved section smooth across the nodes. The
/// nodes of a closed chart repeat past its ends, so that its seam is smooth too.
pub struct SmoothChart {
    parameters: Vec<f64>,
    points: Vec<[f64; 3]>,
    curvatures: Vec<[f64; 3]>,
    turn: Option<[f64; 2]>,
}

impl SmoothChart {
    /// The spline of `chart`, or `None` where the chart is not of degree one
    /// or its node parameters do not increase.
    #[must_use]
    pub fn of(chart: &crate::geometry::nurbs::NurbsCurve) -> Option<Self> {
        if chart.degree() != 1 {
            return None;
        }
        let (_, rest) = chart.knots().as_slice().split_first()?;
        let (_, parameters) = rest.split_last()?;
        let points = chart.pole_rows().raw_points();
        wrapped_nodes(parameters, &points)
            .and_then(|(nodes, points)| {
                Some(Self {
                    turn: Some([*parameters.first()?, *parameters.last()?]),
                    ..Self::new(&nodes, &points)?
                })
            })
            .or_else(|| Self::new(parameters, &points))
    }

    fn new(parameters: &[f64], points: &[Point3]) -> Option<Self> {
        if parameters.len() != points.len() || parameters.len() < 2 {
            return None;
        }
        if parameters.windows(2).any(|pair| pair[0] >= pair[1]) {
            return None;
        }
        let spans: Vec<_> = parameters
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .collect();
        let points: Vec<_> = points.iter().copied().map(<[f64; 3]>::from).collect();
        Some(Self {
            curvatures: second_derivatives(&spans, &points),
            parameters: parameters.to_vec(),
            points,
            turn: None,
        })
    }

    fn sample(&self, u: f64) -> (Point3, Vector3) {
        let u = match self.turn {
            Some([first, last]) if !(first..=last).contains(&u) => {
                first + (u - first).rem_euclid(last - first)
            }
            _ => u,
        };
        let parameters = &self.parameters;
        let span = (parameters
            .partition_point(|parameter| *parameter <= u)
            .max(1)
            - 1)
        .min(parameters.len() - 2);
        let width = parameters[span + 1] - parameters[span];
        let after = (parameters[span + 1] - u) / width;
        let before = (u - parameters[span]) / width;
        let [values, curvatures] =
            [&self.points, &self.curvatures].map(|lane| [lane[span], lane[span + 1]]);
        let point = std::array::from_fn(|axis| {
            after * values[0][axis]
                + before * values[1][axis]
                + ((after * after * after - after) * curvatures[0][axis]
                    + (before * before * before - before) * curvatures[1][axis])
                    * width
                    * width
                    / 6.0
        });
        let slope = std::array::from_fn(|axis| {
            (values[1][axis] - values[0][axis]) / width
                + ((3.0 * before * before - 1.0) * curvatures[1][axis]
                    - (3.0 * after * after - 1.0) * curvatures[0][axis])
                    * width
                    / 6.0
        });
        (Point3::from(point), Vector3::from(slope))
    }
}

/// The nodes of a closed chart with [`SEAM_NODES`] more past each end.
fn wrapped_nodes(parameters: &[f64], points: &[Point3]) -> Option<(Vec<f64>, Vec<Point3>)> {
    let (start, end) = (*points.first()?, *points.last()?);
    let spans = parameters.len().checked_sub(1).filter(|spans| *spans > 1)?;
    if points.len() != parameters.len() || !closes_within_rounding(start, start.distance(end)) {
        return None;
    }
    let period = parameters[spans] - parameters[0];
    let turned = |node: usize, turns: f64| (parameters[node] + turns * period, points[node]);
    let turns = |nodes: usize| f64_from_index(nodes.div_ceil(spans)).unwrap_or(f64::NAN);
    let before = (1..=SEAM_NODES)
        .rev()
        .map(|back| turned((spans - back % spans) % spans, -turns(back)));
    let after = (1..=SEAM_NODES).map(|ahead| turned((ahead - 1) % spans + 1, turns(ahead)));
    let nodes = parameters.iter().copied().zip(points.iter().copied());
    Some(before.chain(nodes).chain(after).unzip())
}

fn rolling_ball_section(
    closest: impl FnMut(usize, Point3) -> Result<Option<Point3>, EvaluationFailure<Point3>>,
    seed: Point3,
    tangent: Vector3,
    radius: f64,
) -> Result<Option<RollingBallSection>, EvaluationFailure<Point3>> {
    anchored_rolling_ball_section(closest, seed, seed, None, tangent, radius)
}

fn anchored_rolling_ball_section(
    mut closest: impl FnMut(usize, Point3) -> Result<Option<Point3>, EvaluationFailure<Point3>>,
    start: Point3,
    target: Point3,
    anchor: Option<usize>,
    tangent: Vector3,
    radius: f64,
) -> Result<Option<RollingBallSection>, EvaluationFailure<Point3>> {
    let Some(seed_tangent) = unit(tangent) else {
        return Ok(None);
    };
    let mut center = start;
    let mut plane_gain = 1.0;
    let mut last_plane_residual = 0.0;
    let mut settled = None;
    for iteration in 0..SECTION_ITERATIONS {
        let (Some(first), Some(second)) = (closest(0, center)?, closest(1, center)?) else {
            return Ok(None);
        };
        let Some((normals, distances)) = NormalPair::from_contacts(center, [first, second]) else {
            return Ok(None);
        };
        let tangent = normals.tangent().unwrap_or(seed_tangent);
        let held = match anchor {
            Some(0) => first,
            Some(_) => second,
            None => center,
        };
        let residuals = [
            distances[0] - radius,
            distances[1] - radius,
            difference(held, target).dot(tangent),
        ];
        let rounding = section_rounding(&[center, first, second], radius.abs());
        let residual_tol = SECTION_RESIDUAL.max(rounding);
        let plane_tol = SECTION_PLANE_RESIDUAL.max(rounding);
        if residuals.iter().all(|value| value.abs() <= residual_tol) {
            return Ok(Some(RollingBallSection {
                center,
                contacts: [first, second],
            }));
        }
        settled = (residuals[0].abs() <= residual_tol
            && residuals[1].abs() <= residual_tol
            && residuals[2].abs() <= plane_tol)
            .then_some(RollingBallSection {
                center,
                contacts: [first, second],
            });
        if iteration >= SECTION_PLAIN_ITERATIONS && last_plane_residual != 0.0 {
            let response = (1.0 - residuals[2] / last_plane_residual) / plane_gain;
            plane_gain = if response > 0.0 { 1.0 / response } else { 1.0 };
            if residuals[2] != 0.0 {
                plane_gain = plane_gain.min((radius / residuals[2].abs()).max(1.0));
            }
        }
        last_plane_residual = residuals[2];
        let changes = [-residuals[0], -residuals[1], -residuals[2] * plane_gain];
        if let Some(step) = normals.step(tangent, changes, SECTION_MIN_DETERMINANT) {
            center = offset(center, &step);
            continue;
        }
        if normals.cross().norm() >= SECTION_MIN_DETERMINANT {
            return Ok(None);
        }
        let [first_normal, second_normal] = normals.normals();
        let sign = if first_normal.dot(second_normal) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let normal_step = 0.5 * (changes[0] + sign * changes[1]);
        let projected = Vector3::new(
            tangent.x - first_normal.x * tangent.dot(first_normal),
            tangent.y - first_normal.y * tangent.dot(first_normal),
            tangent.z - first_normal.z * tangent.dot(first_normal),
        );
        let max_plane_step = radius.abs().max(1.0);
        let plane_step = match unit(projected) {
            Some(direction) if direction.dot(tangent).abs() >= PARALLEL_PLANE_COSINE => {
                let raw = changes[2] / direction.dot(tangent);
                if raw.is_finite() {
                    (raw.clamp(-max_plane_step, max_plane_step), direction)
                } else {
                    (0.0, first_normal)
                }
            }
            _ => (0.0, first_normal),
        };
        let next = offset(center, &[(normal_step, first_normal), plane_step]);
        if !next.is_finite() {
            return Ok(None);
        }
        center = next;
    }
    Ok(settled)
}

fn axial_parts(point: Point3, origin: Point3, axis: Vector3) -> Option<(f64, Vector3)> {
    let arm = difference(point, origin);
    let along = arm.dot(axis);
    let radial = Vector3::new(
        arm.x - along * axis.x,
        arm.y - along * axis.y,
        arm.z - along * axis.z,
    );
    Some((along, unit(radial)?))
}

fn difference(to: Point3, from: Point3) -> Vector3 {
    Vector3::new(to.x - from.x, to.y - from.y, to.z - from.z)
}

pub(super) fn unit(vector: Vector3) -> Option<Vector3> {
    let length = vector.norm();
    (length.is_finite() && length > 0.0)
        .then(|| Vector3::new(vector.x / length, vector.y / length, vector.z / length))
}

#[cfg(test)]
mod tests {
    use super::{
        closest_nurbs_point, exact_blend_rail_point, exact_intersection_point, intersection_point,
        rolling_ball_section, spine_parameter, unit, BlendSurfacePayload, SmoothChart, SpineSeeds,
        Support,
    };
    use crate::eval::admission::EvaluationAdmission;
    use crate::geometry::analytic::{ConeSurface, CylinderSurface, PlaneSurface, SphereSurface};
    use crate::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
    use crate::ids::{CurveId, SurfaceId};
    use crate::math::{Point3, Vector3};
    use crate::scalar::FinitePoint3;

    fn supports(geometry: &[SurfaceGeometry; 2]) -> [Support<'_, 'static, 'static>; 2] {
        [
            Support::new(EvaluationAdmission::Standard, &geometry[0]),
            Support::new(EvaluationAdmission::Standard, &geometry[1]),
        ]
    }

    fn plane_and_nurbs_wall() -> [SurfaceGeometry; 2] {
        let plane = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 100.0, 100.0], false);
        let wall = NurbsSurface::new(
            axis(),
            axis(),
            NurbsPoleGrid::Polynomial {
                rows: vec![
                    vec![
                        Point3::new(0.0, -50.0, -50.0),
                        Point3::new(0.0, -50.0, 50.0),
                    ],
                    vec![Point3::new(0.0, 50.0, -50.0), Point3::new(0.0, 50.0, 50.0)],
                ],
            },
            false,
        )
        .unwrap();
        [
            SurfaceGeometry::Solved(plane),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(wall)),
        ]
    }

    fn swept_circle_model(
        radius: f64,
        offset_distance: f64,
        rational: bool,
    ) -> (crate::CadIr, [crate::ids::SurfaceId; 2]) {
        use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition as Definition;
        use crate::geometry::surface_payloads::{
            LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
        };
        use crate::geometry::{Curve, CurveGeometry, ProceduralSurface, Surface};
        use crate::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
        let mut ir = crate::CadIr::empty();
        let mut ids = [
            SurfaceId::mint("test:sweep:left#0").unwrap(),
            SurfaceId::mint("test:sweep:right#0").unwrap(),
        ];
        for (side, x) in [-3.0, 3.0].into_iter().enumerate() {
            let curve = CurveId::mint(format!("test:sweep:curve#{side}")).unwrap();
            let geometry = if rational {
                let poles = [
                    (1.0, 0.0),
                    (1.0, 1.0),
                    (0.0, 1.0),
                    (-1.0, 1.0),
                    (-1.0, 0.0),
                    (-1.0, -1.0),
                    (0.0, -1.0),
                    (1.0, -1.0),
                    (1.0, 0.0),
                ]
                .map(|(u, v)| Point3::new(x + radius * u, radius * v, 0.0))
                .to_vec();
                SolvedCurveGeometry::Nurbs(
                    NurbsCurve::from_lanes(
                        2,
                        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
                        poles,
                        Some(vec![
                            1.0,
                            0.5_f64.sqrt(),
                            1.0,
                            0.5_f64.sqrt(),
                            1.0,
                            0.5_f64.sqrt(),
                            1.0,
                            0.5_f64.sqrt(),
                            1.0,
                        ]),
                        false,
                    )
                    .unwrap(),
                )
            } else {
                SolvedCurveGeometry::Circle(
                    crate::geometry::analytic::CircleCurve::try_new(
                        Point3::new(x, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        radius,
                    )
                    .unwrap(),
                )
            };
            ir.geometry
                .curves
                .push(Curve::new(curve.clone(), CurveGeometry::Solved(geometry)));
            let base = crate::ids::SurfaceId::mint(format!("test:sweep:base#{side}")).unwrap();
            let construction =
                ProceduralSurfaceId::mint(format!("test:sweep:construction#{side}")).unwrap();
            ir.geometry.surfaces.push(Surface::new(
                base.clone(),
                SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            ));
            ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                construction,
                Definition::LinearSweep(
                    LinearSweepSurfaceConstruction::try_new(curve, Vector3::new(0.0, 0.0, 7.0))
                        .unwrap(),
                ),
                None,
            ));
            if offset_distance == 0.0 {
                ids[side] = base;
                continue;
            }
            let construction =
                ProceduralSurfaceId::mint(format!("test:sweep:offset#{side}")).unwrap();
            ir.geometry.surfaces.push(Surface::new(
                ids[side].clone(),
                SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            ));
            ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                construction,
                Definition::Offset(OffsetSurfaceConstruction::neutral(
                    base,
                    crate::scalar::FiniteReal::new(offset_distance).unwrap(),
                )),
                None,
            ));
        }
        (ir, ids)
    }

    #[test]
    fn degree_one_sweep_spine_is_recentred_and_has_a_domain_and_exact_rail() {
        use crate::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
        use crate::geometry::{Curve, CurveGeometry};
        let (mut ir, ids) = swept_circle_model(2.0, 0.0, true);
        let spine = crate::ids::CurveId::mint("test:sweep:spine#0").unwrap();
        let chart = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![
                Point3::new(0.0, 4.0, -2.0),
                Point3::new(0.0, 4.2, 0.0),
                Point3::new(0.0, 4.0, 2.0),
            ],
            None,
            false,
        )
        .unwrap();
        ir.geometry.curves.push(Curve::new(
            spine.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(chart)),
        ));
        let payload = BlendSurfacePayload::try_new(
            ids.clone().map(|surface| {
                Some(BlendSupport {
                    surface,
                    reversed: false,
                })
            }),
            Some(spine),
            BlendRadiusLaw::Constant {
                signed_radius: crate::scalar::Length::new(3.0).unwrap(),
            },
            BlendCrossSection::Circular,
            None,
        )
        .unwrap();
        let index = crate::index::ModelIndex::build(&ir);
        let points = [0.25, 0.5, 1.0, 1.5, 1.75].map(|u| {
            super::spine_rolling_ball_point(EvaluationAdmission::Standard, &index, &payload, u, 0.5)
                .unwrap()
                .get()
        });
        for point in points {
            assert!(point.x.abs() < 1e-9);
            assert!((point.y - 1.0).abs() < 1e-9);
        }
        assert!(super::spine_rolling_ball_domain(
            EvaluationAdmission::Standard,
            &index,
            &payload,
            &points,
            false
        )
        .unwrap()
        .is_some());
        let supports = ids
            .each_ref()
            .map(|id| super::support_geometry(EvaluationAdmission::Standard, &index, id).unwrap());
        let rail = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(-1.8, 1.6, -2.0), Point3::new(-1.8, 1.6, 2.0)],
            None,
            false,
        )
        .unwrap();
        let point = super::exact_blend_rail_point(
            EvaluationAdmission::Standard,
            supports,
            0,
            3.0,
            &SmoothChart::of(&rail).unwrap(),
            0.5,
        )
        .unwrap()
        .get();
        assert!(distance(point, Point3::new(-1.8, 1.6, 0.0)) < 1e-9);
    }

    #[test]
    fn swept_circles_and_offsets_match_cylinder_sections() {
        use super::{support_geometry, supported_section, Support};
        for rational in [false, true] {
            for (radius, offset_distance) in [(2.0, 0.0), (1.0, 1.0), (3.0, -1.0)] {
                let (ir, ids) = swept_circle_model(radius, offset_distance, rational);
                let index = crate::index::ModelIndex::build(&ir);
                let supports = ids
                    .each_ref()
                    .map(|id| support_geometry(EvaluationAdmission::Standard, &index, id).unwrap());
                let cylinders = [-3.0, 3.0].map(|x| {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                        CylinderSurface::try_new(
                            Point3::new(x, 0.0, 0.0),
                            Vector3::new(0.0, 0.0, 1.0),
                            Vector3::new(1.0, 0.0, 0.0),
                            2.0,
                        )
                        .unwrap(),
                    ))
                });
                for z in [-2.0, 0.0, 9.0] {
                    let seed = Point3::new(0.0, 4.2, z);
                    let tangent = Vector3::new(0.0, 0.0, 1.0);
                    let (section, _) = supported_section(
                        EvaluationAdmission::Standard,
                        supports,
                        seed,
                        tangent,
                        3.0,
                    )
                    .unwrap()
                    .unwrap();
                    let (expected, _) = supported_section(
                        EvaluationAdmission::Standard,
                        cylinders.each_ref().map(super::SectionSupport::Surface),
                        seed,
                        tangent,
                        3.0,
                    )
                    .unwrap()
                    .unwrap();
                    assert!(distance(section.center, Point3::new(0.0, 4.0, z)) < 1e-9);
                    assert!(distance(section.contacts[0], Point3::new(-1.8, 1.6, z)) < 1e-9);
                    assert!(distance(section.contacts[1], Point3::new(1.8, 1.6, z)) < 1e-9);
                    for i in 0..=10 {
                        let v = f64::from(i) / 10.0;
                        let point = super::minor_circular_arc_point(
                            section.center,
                            section.contacts[0],
                            section.contacts[1],
                            3.0,
                            v,
                        )
                        .unwrap();
                        let target = super::minor_circular_arc_point(
                            expected.center,
                            expected.contacts[0],
                            expected.contacts[1],
                            3.0,
                            v,
                        )
                        .unwrap();
                        assert!(distance(point, target) < 1e-9);
                    }
                }
                let mut support = Support::from_section(EvaluationAdmission::Standard, supports[0]);
                for u in [0.2, 0.7] {
                    let p = crate::eval::model_surface_point_by_id(
                        EvaluationAdmission::Standard,
                        &index,
                        &ids[0],
                        u,
                        2.0,
                    )
                    .unwrap()
                    .get();
                    let foot = support.closest_foot(p).unwrap().unwrap();
                    assert!(distance(p, foot) < 1e-9);
                }
                assert!(supported_section(
                    EvaluationAdmission::Standard,
                    supports,
                    Point3::new(0.0, 4.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    0.5
                )
                .unwrap()
                .is_none());
            }
        }
    }

    #[test]
    fn sweep_foot_rejects_ambiguous_axis_and_normalizes_direction() {
        let curve = SolvedCurveGeometry::Circle(
            crate::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        );
        let direction = Vector3::new(0.0, 0.0, 7.0);
        assert!(super::sweep_foot(
            EvaluationAdmission::Standard,
            &curve,
            direction,
            Point3::new(0.0, 0.0, 3.0),
            None
        )
        .unwrap()
        .is_none());
        let (foot, _, _) = super::sweep_foot(
            EvaluationAdmission::Standard,
            &curve,
            direction,
            Point3::new(3.0, 0.0, 4.0),
            None,
        )
        .unwrap()
        .unwrap();
        assert!(distance(foot, Point3::new(2.0, 0.0, 4.0)) < 1e-9);
    }

    #[test]
    fn sweep_foot_does_not_reuse_a_stationary_maximum() {
        let (ir, ids) = swept_circle_model(2.0, 0.0, true);
        let index = crate::index::ModelIndex::build(&ir);
        let section =
            super::support_geometry(EvaluationAdmission::Standard, &index, &ids[0]).unwrap();
        let mut support = Support::from_section(EvaluationAdmission::Standard, section);
        support.parameters = Some([2.0, 0.0]);
        let foot = support
            .closest_foot(Point3::new(2.0, 0.0, 1.0))
            .unwrap()
            .unwrap();
        assert!(distance(foot, Point3::new(-1.0, 0.0, 1.0)) < 1e-9);
    }

    #[test]
    fn sweep_foot_does_not_use_a_clamped_endpoint_as_a_surface_normal_foot() {
        let curve = SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                None,
                false,
            )
            .unwrap(),
        );
        assert!(super::sweep_foot(
            EvaluationAdmission::Standard,
            &curve,
            Vector3::new(0.0, 0.0, 1.0),
            Point3::new(3.0, 1.0, 0.0),
            None
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn sweep_offset_rejects_a_collapsed_or_inverted_section() {
        for rational in [false, true] {
            for distance in [-2.0, -3.0] {
                let (ir, ids) = swept_circle_model(2.0, distance, rational);
                let index = crate::index::ModelIndex::build(&ir);
                let section =
                    super::support_geometry(EvaluationAdmission::Standard, &index, &ids[0])
                        .unwrap();
                let mut support = Support::from_section(EvaluationAdmission::Standard, section);
                assert!(support
                    .closest_foot(Point3::new(2.0, 0.0, 1.0))
                    .unwrap()
                    .is_none());
            }
        }
    }

    #[test]
    fn the_foot_on_a_closed_swept_circle_crosses_its_seam() {
        let (ir, ids) = swept_circle_model(2.0, 0.0, true);
        let index = crate::index::ModelIndex::build(&ir);
        let support =
            super::support_geometry(EvaluationAdmission::Standard, &index, &ids[0]).unwrap();
        let mut support = Support::from_section(EvaluationAdmission::Standard, support);
        for angle in [-0.1_f64, 0.1, -0.1] {
            let (sine, cosine) = angle.sin_cos();
            let foot = support
                .closest_foot(Point3::new(-3.0 + 5.0 * cosine, 5.0 * sine, 1.0))
                .unwrap()
                .unwrap();
            let expected = Point3::new(-3.0 + 2.0 * cosine, 2.0 * sine, 1.0);
            assert!(distance(foot, expected) < 1e-9);
        }
    }

    #[test]
    fn point_just_past_a_spine_end_continues_the_parameter_and_a_far_one_has_none() {
        let mut ir = crate::examples::unit_cube().unwrap();
        let spine = CurveId::mint("test:spine:curve#chart").unwrap();
        let chart = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 5.0, 10.0, 10.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(5.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap();
        ir.geometry.curves.push(crate::geometry::Curve::new(
            spine.clone(),
            crate::geometry::CurveGeometry::Solved(crate::geometry::SolvedCurveGeometry::Nurbs(
                chart,
            )),
        ));
        let index = crate::index::ModelIndex::new_model_only(&ir);
        let seeds = SpineSeeds::from_spine(EvaluationAdmission::Standard, &index, &spine).unwrap();
        let parameter = |x: f64| {
            spine_parameter(
                EvaluationAdmission::Standard,
                &index,
                &seeds,
                [0.0, 10.0],
                Point3::new(x, 1.0, 0.0),
            )
            .unwrap()
        };
        assert!((parameter(5.0).unwrap() - 5.0).abs() < 1.0e-9);
        assert!((parameter(10.4).unwrap() - 10.4).abs() < 1.0e-9);
        assert!((parameter(-0.4).unwrap() + 0.4).abs() < 1.0e-9);
        assert_eq!(parameter(16.0), None);
        assert_eq!(parameter(-6.0), None);
    }

    #[test]
    fn section_held_through_a_point_near_the_axis_of_the_center_curve_is_solved() {
        let closest = |side: usize, point: Point3| {
            Ok(Some(if side == 0 {
                Point3::new(point.x, point.y, 0.0)
            } else {
                let scale = 9.0 / point.x.hypot(point.y);
                Point3::new(point.x * scale, point.y * scale, point.z)
            }))
        };
        let start = Point3::new(10.0 * 0.5_f64.cos(), 10.0 * 0.5_f64.sin(), 1.0);
        let target = Point3::new(0.05, 0.0, 1.0);
        let section = super::anchored_rolling_ball_section(
            closest,
            start,
            target,
            None,
            Vector3::new(0.0, 1.0, 0.0),
            1.0,
        )
        .unwrap()
        .unwrap();
        assert!((section.center.x - 10.0).abs() < 1.0e-7);
        assert!(section.center.y.abs() < 1.0e-7);
        assert!((section.center.z - 1.0).abs() < 1.0e-7);
    }

    #[test]
    fn shared_support_feet_keep_the_point_seed_and_work_of_each_slice() {
        use crate::eval::nurbs_projection::SupportFeet;
        use cadmpeg_core::decode::WorkBudget;
        use std::sync::Arc;

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let [_, wall] = plane_and_nurbs_wall();
        let shared = Arc::new(SupportFeet::default());
        let project = |limit, point, start| {
            let budget = WorkBudget::new(limit);
            let result =
                EvaluationAdmission::Decode(&ctx).within_work_slice(&budget, |admission| {
                    let mut support = Support::new(admission, &wall);
                    support.parameters = start;
                    let contact = support.closest_foot(point)?;
                    Ok((contact, support.parameters))
                });
            (result, budget.consumed(), budget.exhausted())
        };
        let point = Point3::new(1.0, 0.0, 0.0);
        let direct = project(100_000, point, None);
        assert_eq!(direct.0.unwrap().0, Some(Point3::new(0.0, 0.0, 0.0)));
        let work = direct.1;
        assert!(work > 0);
        assert_eq!(shared.scope(|| project(work, point, None)), direct);
        let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = wall.solved() else {
            panic!("unexpected branch")
        };
        let budget = WorkBudget::new(work);
        let hit = shared.scope(|| {
            EvaluationAdmission::Decode(&ctx).within_work_slice(&budget, |admission| {
                crate::eval::nurbs_projection::foot(admission, nurbs, point, None, || {
                    panic!("equal support query ran twice")
                })
            })
        });
        let (contact, seed) = direct.0.unwrap();
        assert_eq!(hit.unwrap(), contact.zip(seed));
        assert_eq!(budget.consumed(), work);
        for (target, start) in [
            (point, None),
            (point, Some([50.0, 50.0])),
            (Point3::new(1.0, 2.0, 3.0), None),
        ] {
            for limit in [work - 1, work, work + 1, 0, 100_000] {
                let baseline = project(limit, target, start);
                assert_eq!(shared.scope(|| project(limit, target, start)), baseline);
            }
        }
    }

    #[test]
    fn closest_point_near_a_center_of_curvature_converges_to_the_foot() {
        let linear = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let quadratic = NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false);
        let row = |x: f64, z: f64| vec![Point3::new(x, -1.0, z), Point3::new(x, 1.0, z)];
        let parabola = NurbsSurface::new(
            quadratic,
            linear,
            NurbsPoleGrid::Polynomial {
                rows: vec![row(-1.0, 1.0), row(0.0, -1.0), row(1.0, 1.0)],
            },
            false,
        )
        .unwrap();
        let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(parabola));
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &geometry else {
            panic!("unexpected branch");
        };
        let (foot, parameters) = closest_nurbs_point(
            EvaluationAdmission::Standard,
            &geometry,
            nurbs,
            Point3::new(0.0, 0.0, 0.49),
            Some([0.6, 0.5]),
        )
        .unwrap()
        .unwrap();
        assert!(foot.x.abs() < 1.0e-9 && foot.y.abs() < 1.0e-9 && foot.z.abs() < 1.0e-9);
        assert!((parameters[0] - 0.5).abs() < 1.0e-9);
    }

    #[test]
    fn ball_on_a_plane_and_a_cliff_edge_touches_the_plane_and_passes_through_the_edge() {
        let plane = SolvedSurfaceGeometry::Plane(
            crate::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let plane = SurfaceGeometry::Solved(plane);
        let edge = crate::geometry::SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 6.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
        );
        let (section, _) = super::supported_section(
            crate::eval::admission::EvaluationAdmission::Standard,
            [
                super::SectionSupport::Edge(&edge),
                super::SectionSupport::Surface(&plane),
            ],
            Point3::new(3.0, 2.0, 4.0),
            Vector3::new(0.0, 1.0, 0.0),
            5.0,
        )
        .unwrap()
        .unwrap();

        assert!(distance(section.contacts[0], Point3::new(0.0, 2.0, 6.0)) < 1e-9);
        assert!(section.contacts[1].z.abs() < 1e-9);
        assert!((section.center.z - 5.0).abs() < 1e-9);
        assert!((distance(section.center, section.contacts[0]) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn a_spine_blend_has_the_partials_of_its_points() {
        use crate::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
        use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition as Definition;
        use crate::geometry::{Curve, CurveGeometry, ProceduralSurface, Surface};
        use crate::ids::ProceduralSurfaceId;

        fn add_curve(ir: &mut crate::CadIr, name: &str, geometry: SolvedCurveGeometry) -> CurveId {
            let id = CurveId::mint(format!("test:blend:{name}#0")).unwrap();
            ir.geometry
                .curves
                .push(Curve::new(id.clone(), CurveGeometry::Solved(geometry)));
            id
        }
        fn add_surface(
            ir: &mut crate::CadIr,
            name: &str,
            solved: SolvedSurfaceGeometry,
        ) -> SurfaceId {
            let id = SurfaceId::mint(format!("test:blend:{name}#0")).unwrap();
            ir.geometry
                .surfaces
                .push(Surface::new(id.clone(), SurfaceGeometry::Solved(solved)));
            id
        }
        fn add_blend(
            ir: &mut crate::CadIr,
            name: &str,
            supports: [Option<SurfaceId>; 2],
            spine: CurveId,
            radius: f64,
        ) -> SurfaceId {
            let id = SurfaceId::mint(format!("test:blend:{name}#0")).unwrap();
            let construction =
                ProceduralSurfaceId::mint(format!("test:blend:{name}-construction#0")).unwrap();
            ir.geometry.surfaces.push(Surface::new(
                id.clone(),
                SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            ));
            let payload = BlendSurfacePayload::try_new(
                supports.map(|support| {
                    support.map(|surface| BlendSupport {
                        surface,
                        reversed: false,
                    })
                }),
                Some(spine),
                BlendRadiusLaw::Constant {
                    signed_radius: crate::scalar::Length::new(radius).unwrap(),
                },
                BlendCrossSection::Circular,
                None,
            )
            .unwrap();
            ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                construction,
                Definition::Blend(payload),
                None,
            ));
            id
        }
        let arch = |poles: [[f64; 3]; 3]| {
            SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    poles.map(Point3::from).to_vec(),
                    None,
                    false,
                )
                .unwrap(),
            )
        };
        let round = |radius: f64, height: f64| {
            SolvedCurveGeometry::Circle(
                crate::geometry::analytic::CircleCurve::try_new(
                    Point3::new(0.0, 0.0, height),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                )
                .unwrap(),
            )
        };
        let plane = |normal: Vector3, reference: Vector3| {
            SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(Point3::new(0.0, 0.0, 0.0), normal, reference).unwrap(),
            )
        };
        let up = Vector3::new(0.0, 0.0, 1.0);
        let along = Vector3::new(1.0, 0.0, 0.0);
        let mut cases = Vec::new();

        let mut ir = crate::CadIr::empty();
        let supports = [
            add_surface(&mut ir, "upright", cylinder(up, along, 30.0)),
            add_surface(
                &mut ir,
                "across",
                cylinder(along, Vector3::new(0.0, 1.0, 0.0), 20.0),
            ),
        ];
        let spine = arch([[28.2, 20.7, 14.0], [29.4, 19.2, 16.2], [30.4, 17.4, 18.0]]);
        let spine = add_curve(&mut ir, "spine", spine);
        let blend = add_blend(&mut ir, "blend", supports.map(Some), spine, 5.0);
        cases.push(("crossing cylinders", ir, blend));

        for rational in [false, true] {
            let (mut ir, [sweep, _]) = swept_circle_model(2.0, 0.5, rational);
            let tilted = plane(Vector3::new(0.0, 0.8, 0.6), along);
            let tilted = add_surface(&mut ir, "tilted", tilted);
            let on_center = |angle: f64| {
                let y = 3.5 * angle.sin();
                [-3.0 + 3.5 * angle.cos(), y, (1.0 - 0.8 * y) / 0.6]
            };
            let spine = arch([0.2, 0.5, 0.8].map(on_center));
            let spine = add_curve(&mut ir, "spine", spine);
            let blend = add_blend(&mut ir, "blend", [Some(sweep), Some(tilted)], spine, 1.0);
            cases.push(("offset sweep and plane", ir, blend));
        }

        let mut ir = crate::CadIr::empty();
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let rows = [
            [[0.0, -5.0, -5.0], [1.0, -5.0, 5.0]],
            [[0.5, 5.0, -5.0], [-0.5, 5.0, 5.0]],
        ];
        let rows = rows.map(|row| row.map(Point3::from).to_vec()).to_vec();
        let twisted =
            NurbsSurface::new(axis(), axis(), NurbsPoleGrid::Polynomial { rows }, false).unwrap();
        let supports = [
            add_surface(&mut ir, "twisted", SolvedSurfaceGeometry::Nurbs(twisted)),
            add_surface(&mut ir, "floor", plane(up, along)),
        ];
        let spine = arch([[1.4, -2.0, 1.0], [1.2, 0.0, 1.0], [1.1, 2.0, 1.0]]);
        let spine = add_curve(&mut ir, "spine", spine);
        let blend = add_blend(&mut ir, "blend", supports.map(Some), spine, 1.0);
        cases.push(("twisted patch and plane", ir, blend));

        let mut ir = crate::CadIr::empty();
        let edge = add_curve(&mut ir, "edge", round(10.0, 3.0));
        let edge = add_blend(&mut ir, "cliff", [None, None], edge, 0.0);
        let floor = add_surface(&mut ir, "floor", plane(up, along));
        let spine = arch([[11.8, -1.0, 2.0], [11.9, 0.5, 2.1], [11.6, 2.0, 1.9]]);
        let spine = add_curve(&mut ir, "spine", spine);
        let blend = add_blend(&mut ir, "blend", [Some(edge), Some(floor)], spine, 2.0);
        cases.push(("circular edge and plane", ir, blend));

        for (name, ir, blend) in cases {
            let index = crate::index::ModelIndex::build(&ir);
            let at = |u: f64, v: f64| {
                crate::eval::model_surface_point_by_id(
                    EvaluationAdmission::Standard,
                    &index,
                    &blend,
                    u,
                    v,
                )
                .unwrap_or_else(|failure| panic!("{name} at {u}, {v}: {failure:?}"))
                .get()
            };
            for [u, v] in [[0.3, 0.25], [0.5, 0.5], [0.7, 0.0], [0.6, 1.0]] {
                let partials = crate::eval::model_surface_partials_by_id(
                    EvaluationAdmission::Standard,
                    &index,
                    &blend,
                    u,
                    v,
                )
                .unwrap_or_else(|failure| panic!("{name} at {u}, {v}: {failure:?}"));
                assert!(distance(partials.point.get(), at(u, v)) < 1.0e-9);
                let step = 1.0e-4;
                let slope = |[du, dv]: [f64; 2]| {
                    super::difference(at(u + du, v + dv), at(u - du, v - dv)).scale(0.5 / step)
                };
                for (stated, expected) in [
                    (partials.du.get(), slope([step, 0.0])),
                    (partials.dv.get(), slope([0.0, step])),
                ] {
                    assert!(
                        (stated - expected).norm() < 1.0e-5 * (1.0 + expected.norm()),
                        "{name} at {u}, {v}: {stated:?} {expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_spine_closes_where_its_domain_ends_at_its_start() {
        let closes = |spine: NurbsCurve| {
            let domain = crate::geometry::nurbs::nurbs_curve_parameter_domain(&spine).unwrap();
            super::spine_closes(
                crate::eval::admission::EvaluationAdmission::Standard,
                &SolvedCurveGeometry::Nurbs(spine),
                domain.endpoints(),
            )
            .unwrap()
        };
        let ring = |degree, knots| {
            let poles = vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(0.0, 0.0, 0.0),
            ];
            NurbsCurve::from_lanes(degree, knots, poles, None, false).unwrap()
        };
        assert!(closes(ring(1, vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0])));
        assert!(!closes(ring(2, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0])));
        assert!(!closes(chart_along_y(0.0, 0.0)));
    }

    #[test]
    fn a_spine_closes_within_the_rounding_of_its_distance_from_the_origin() {
        let closes = |x: f64, gap: f64| {
            let poles = vec![
                Point3::new(x, 0.0, 0.0),
                Point3::new(x, 10.0, 0.0),
                Point3::new(x, 0.0, 10.0),
                Point3::new(x, gap, 0.0),
            ];
            let knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0];
            super::spine_closes(
                crate::eval::admission::EvaluationAdmission::Standard,
                &SolvedCurveGeometry::Nurbs(
                    NurbsCurve::from_lanes(1, knots, poles, None, false).unwrap(),
                ),
                [0.0, 3.0],
            )
            .unwrap()
        };
        assert!(closes(1.0e5, 5.0e-9));
        assert!(!closes(0.0, 5.0e-10));
    }

    #[test]
    fn a_closed_chart_is_smooth_at_its_seam() {
        let ring = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(0.0, 0.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap();
        let chart = SmoothChart::of(&ring).unwrap();
        let [(start, leaving), (end, arriving)] = [0.0, 4.0].map(|u| chart.sample(u));
        assert!(distance(start, end) < 1.0e-12);
        assert!(
            (leaving - arriving).norm() < 1.0e-12,
            "{leaving:?} {arriving:?}"
        );
        assert!((leaving - Vector3::new(0.75, -0.75, 0.0)).norm() < 1.0e-12);
        let (within, _) = chart.sample(1.5);
        for turns in [-20.0, 20.0] {
            let (past, _) = chart.sample(1.5 + 4.0 * turns);
            assert!(distance(within, past) < 1.0e-12, "{past:?}");
        }
    }

    fn chart_along_y(x: f64, z: f64) -> NurbsCurve {
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 10.0, 10.0],
            vec![Point3::new(x, 0.0, z), Point3::new(x, 10.0, z)],
            None,
            false,
        )
        .unwrap()
    }

    #[test]
    fn intersection_with_a_nurbs_surface_lies_on_both_surfaces() {
        let geometry = plane_and_nurbs_wall();
        let point = exact_intersection_point(
            EvaluationAdmission::Standard,
            [&geometry[0], &geometry[1]],
            &SmoothChart::of(&chart_along_y(0.3, 0.2)).unwrap(),
            4.0,
        )
        .unwrap()
        .get();

        assert!(point.x.abs() < 1.0e-9);
        assert!(point.z.abs() < 1.0e-9);
        assert!((point.y - 4.0).abs() < 1.0e-9);
    }

    #[test]
    fn rail_on_a_nurbs_support_touches_it_one_radius_from_the_other_support() {
        let geometry = plane_and_nurbs_wall();
        let point = exact_blend_rail_point(
            EvaluationAdmission::Standard,
            [&geometry[0], &geometry[1]],
            1,
            5.0,
            &SmoothChart::of(&chart_along_y(0.1, 5.2)).unwrap(),
            4.0,
        )
        .unwrap()
        .get();

        assert!(point.x.abs() < 1.0e-9);
        assert!((point.z - 5.0).abs() < 1.0e-9);
        assert!((point.y - 4.0).abs() < 1.0e-9);
    }

    fn cylinder(axis: Vector3, reference: Vector3, radius: f64) -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), axis, reference, radius).unwrap(),
        )
    }

    fn distance(a: Point3, b: Point3) -> f64 {
        Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z).norm()
    }

    #[test]
    fn section_between_crossing_cylinders_reaches_both_offsets_from_a_poor_seed() {
        let upright = cylinder(
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            30.0,
        );
        let across = cylinder(
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            20.0,
        );
        let seed = Point3::new(28.0, 20.5, 14.5);
        let tangent = Vector3::new(0.5, -0.7, 1.0);

        let supports = [&upright, &across];
        let section = rolling_ball_section(
            |side, point| Ok(supports[side].nearest_point(point).map(FinitePoint3::get)),
            seed,
            tangent,
            5.0,
        )
        .unwrap()
        .unwrap();

        let center = section.center;
        assert!(((center.x * center.x + center.y * center.y).sqrt() - 35.0).abs() < 1.0e-9);
        assert!(((center.y * center.y + center.z * center.z).sqrt() - 25.0).abs() < 1.0e-9);
        assert!((distance(center, section.contacts[0]) - 5.0).abs() < 1.0e-9);
        assert!((distance(center, section.contacts[1]) - 5.0).abs() < 1.0e-9);
        let contact = section.contacts[0];
        assert!(((contact.x * contact.x + contact.y * contact.y).sqrt() - 30.0).abs() < 1.0e-9);
    }

    #[test]
    fn section_between_a_plane_and_an_oblique_cylinder_stays_in_the_seed_plane() {
        let plane = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let axis = Vector3::new(0.5, 0.0, 0.75_f64.sqrt());
        let oblique = cylinder(axis, Vector3::new(0.0, 1.0, 0.0), 15.0);
        let seed = Point3::new(20.0, 3.0, 3.5);
        let tangent = Vector3::new(0.0, 1.0, 0.0);

        let supports = [&plane, &oblique];
        let section = rolling_ball_section(
            |side, point| Ok(supports[side].nearest_point(point).map(FinitePoint3::get)),
            seed,
            tangent,
            3.0,
        )
        .unwrap()
        .unwrap();

        assert!((section.center.z - 3.0).abs() < 1.0e-9);
        assert!(section.contacts[0].z.abs() < 1.0e-9);
        let first = Vector3::new(0.0, 0.0, 1.0);
        let center = section.center;
        let along = center.x * axis.x + center.z * axis.z;
        let second = Vector3::new(
            center.x - along * axis.x,
            center.y,
            center.z - along * axis.z,
        );
        let curve_tangent = first.cross(second);
        let arm = Vector3::new(center.x - seed.x, center.y - seed.y, center.z - seed.z);
        assert!(arm.dot(curve_tangent).abs() < 1.0e-6 * curve_tangent.norm());
    }

    #[test]
    fn intersection_of_crossing_cylinders_lies_on_both_from_an_off_curve_seed() {
        let upright = cylinder(
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            30.0,
        );
        let across = cylinder(
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            20.0,
        );

        let geometry = [
            SurfaceGeometry::Solved(upright),
            SurfaceGeometry::Solved(across),
        ];
        let point = intersection_point(supports(&geometry), Point3::new(23.0, 12.5, 15.5))
            .unwrap()
            .unwrap();

        assert!(((point.x * point.x + point.y * point.y).sqrt() - 30.0).abs() < 1.0e-9);
        assert!(((point.y * point.y + point.z * point.z).sqrt() - 20.0).abs() < 1.0e-9);
    }

    #[test]
    fn tangent_contact_of_equal_cylinders_is_kept_as_an_intersection_point() {
        let upright = cylinder(
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            20.0,
        );
        let across = cylinder(
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            20.0,
        );
        let contact = Point3::new(0.0, 20.0, 0.0);

        let geometry = [
            SurfaceGeometry::Solved(upright),
            SurfaceGeometry::Solved(across),
        ];
        let point = intersection_point(supports(&geometry), contact)
            .unwrap()
            .unwrap();

        assert!(distance(point, contact) < 1.0e-12);
    }

    #[test]
    fn a_curve_of_two_surfaces_keeps_the_point_where_they_are_tangent() {
        let upright = |radius| {
            let (up, along) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
            SurfaceGeometry::Solved(cylinder(up, along, radius))
        };
        let across = {
            let (axis, along) = (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0));
            SurfaceGeometry::Solved(cylinder(axis, along, 20.0))
        };
        let tangent = Point3::new(0.0, 20.0, 0.0);
        let beside = Point3::new(5.0, 375.0_f64.sqrt(), 5.0);
        let near = |radius, seed| {
            let first = upright(radius);
            super::SurfaceIntersection {
                admission: EvaluationAdmission::Standard,
                operands: supports(&[first, across.clone()])
                    .map(|support| super::Operand::Surface(Box::new(support))),
                rail: None,
                crosses: false,
            }
            .point_near(seed)
            .unwrap()
        };
        assert!(distance(near(20.0, beside).unwrap(), beside) < 1.0e-9);
        assert!(distance(near(20.0, tangent).unwrap(), tangent) < 1.0e-12);
        assert_eq!(near(20.0 + 5.0e-7, tangent), None);
    }

    #[test]
    fn an_intersection_past_the_border_of_a_patch_has_no_point() {
        let wall = plane_and_nurbs_wall()[1].clone();
        let across = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 5.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
        let geometry = [wall, across];
        let at = |z| intersection_point(supports(&geometry), Point3::new(0.0, 5.0, z)).unwrap();
        assert_eq!(at(49.5), Some(Point3::new(0.0, 5.0, 49.5)));
        assert_eq!(at(50.5), None);
    }

    #[test]
    fn a_stated_reach_admits_a_point_past_a_border_but_not_off_a_surface() {
        // Two flat patches with a slit of 0.01 between them.
        let patch = |from: f64, to: f64, height: f64| {
            let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
            let row = |x| vec![Point3::new(x, -1.0, height), Point3::new(x, 1.0, height)];
            let rows = vec![row(from), row(to)];
            let grid = NurbsPoleGrid::Polynomial { rows };
            let surface = NurbsSurface::new(axis(), axis(), grid, false).unwrap();
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface))
        };
        let seed = Point3::new(0.004, 0.25, 0.002);
        let near = |height, reach| {
            let slit = [patch(-1.0, 0.0, 0.0), patch(0.01, 1.0, height)];
            super::intersection_point_within(supports(&slit), seed, reach).unwrap()
        };
        let between = near(0.0, 0.02).unwrap();
        assert!(distance(between, Point3::new(0.005, 0.25, 0.0)) < 1.0e-9);
        assert_eq!(near(0.0, 0.005), None);
        assert_eq!(near(0.0, super::INTERSECTION_FOOT_DISTANCE), None);
        // The second patch lies above the first one.
        assert_eq!(near(0.001, 0.02), None);
    }

    #[test]
    fn surfaces_that_touch_along_a_line_have_its_points_and_its_direction() {
        let round = cylinder(
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        );
        let plane = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(1.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
        );
        let geometry = [
            SurfaceGeometry::Solved(round),
            SurfaceGeometry::Solved(plane),
        ];
        for seed in [
            Point3::new(1.0, 0.001, 3.0),
            Point3::new(1.0005, 0.0, 3.0),
            Point3::new(1.0, 0.0, 3.0),
        ] {
            let (point, tangent) = super::surface_intersection_point_near(
                EvaluationAdmission::Standard,
                [&geometry[0], &geometry[1]],
                seed,
                seed,
            )
            .unwrap()
            .unwrap_or_else(|| panic!("no contact from {seed:?}"));
            assert!(distance(point, Point3::new(1.0, 0.0, 3.0)) < 1.0e-4);
            assert!(tangent.z.abs() > 1.0 - 1.0e-6, "{tangent:?}");
        }
    }

    fn floor(height: f64) -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, height),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ))
    }

    #[test]
    fn a_contact_at_the_pole_of_a_sphere_has_a_point_and_no_direction() {
        let ball = SphereSurface::try_new(
            Point3::new(0.0, 0.0, 10.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        );
        let geometry = [
            floor(0.0),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(ball.unwrap())),
        ];
        let contact = Point3::new(0.0, 0.0, 0.0);
        let (point, tangent) = super::intersection_point_with_tangent(supports(&geometry), contact)
            .unwrap()
            .unwrap();
        assert!(distance(point, contact) < 1.0e-12);
        assert_eq!(tangent, None);
    }

    #[test]
    fn parallel_planes_have_common_points_only_where_they_coincide() {
        let seed = Point3::new(3.0, 4.0, 0.0);
        let at = |height| intersection_point(supports(&[floor(0.0), floor(height)]), seed).unwrap();
        assert_eq!(at(0.0), Some(seed));
        assert_eq!(at(5.0e-7), None);
    }

    #[test]
    fn a_rail_contact_lies_on_its_support_and_keeps_the_seed_in_the_section_plane() {
        let upright = cylinder(
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            30.0,
        );
        let across = cylinder(
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            20.0,
        );
        let supports = [&upright, &across];
        let seed = Point3::new(24.0, 18.0, 15.0);
        let start = Point3::new(28.72, 20.0, 15.0);

        let section = super::anchored_rolling_ball_section(
            |side, point| Ok(supports[side].nearest_point(point).map(FinitePoint3::get)),
            start,
            seed,
            Some(0),
            Vector3::new(0.0, 0.0, 1.0),
            5.0,
        )
        .unwrap()
        .unwrap();

        let contact = section.contacts[0];
        assert!(((contact.x * contact.x + contact.y * contact.y).sqrt() - 30.0).abs() < 1.0e-9);
        let center = section.center;
        assert!(((center.y * center.y + center.z * center.z).sqrt() - 25.0).abs() < 1.0e-9);
        assert!((distance(center, contact) - 5.0).abs() < 1.0e-9);
    }

    #[test]
    fn a_rolling_ball_surface_point_is_at_the_radius_from_its_section_center() {
        let upright = cylinder(
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            30.0,
        );
        let across = cylinder(
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            20.0,
        );
        let near_surface = Point3::new(27.0, 18.0, 16.0);
        let geometry = [
            SurfaceGeometry::Solved(upright),
            SurfaceGeometry::Solved(across),
        ];

        let (foot, normal) = super::closest_on_blend(
            &mut supports(&geometry),
            5.0,
            near_surface,
            Vector3::new(0.0, 0.0, 1.0),
        )
        .unwrap()
        .unwrap();

        assert!((normal.norm() - 1.0).abs() < 1.0e-12);
        let arm = Vector3::new(
            near_surface.x - foot.x,
            near_surface.y - foot.y,
            near_surface.z - foot.z,
        );
        assert!(arm.cross(normal).norm() < 1.0e-9);
    }

    fn cone_and_plane(half_angle: f64) -> [SurfaceGeometry; 2] {
        let cone = ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            0.0,
            1.0,
            half_angle,
        );
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 2.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        [
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone.unwrap())),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane.unwrap())),
        ]
    }

    #[test]
    fn a_ball_keeps_its_contact_on_a_nappe_when_it_reaches_through_the_other_one() {
        for (degrees, across, nappe) in [
            (80.0_f64, 3.0, 1.0),
            (80.0, 5.0, -1.0),
            (75.0, 3.0, 1.0),
            (60.0, 1.0, 1.0),
            (45.0, 1.0, -1.0),
            (45.0, 30.0, 1.0),
        ] {
            let geometry = cone_and_plane(degrees.to_radians());
            let (sine, cosine) = degrees.to_radians().sin_cos();
            let along = Vector3::new(sine, 0.0, nappe * cosine);
            let outward = Vector3::new(cosine, 0.0, -nappe * sine);
            let on_cone = Point3::new(0.0, 0.0, 0.0).translated(along, across / sine);
            let center = on_cone.translated(outward, 2.0);
            let contacts = [on_cone, center.translated(Vector3::new(0.0, 1.0, 0.0), 2.0)];
            let close = |actual: Point3, expected: Point3| {
                assert!(
                    distance(actual, expected) < 1.0e-9,
                    "{degrees} {across}: {actual:?}"
                );
            };

            let (section, _) = super::supported_section(
                EvaluationAdmission::Standard,
                [&geometry[0], &geometry[1]].map(super::SectionSupport::Surface),
                center,
                along,
                2.0,
            )
            .unwrap()
            .unwrap();
            close(section.center, center);
            close(section.contacts[0], contacts[0]);

            for (side, contact) in contacts.into_iter().enumerate() {
                let chart = NurbsCurve::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    [-0.1, 0.1]
                        .map(|step| contact.translated(along, step))
                        .to_vec(),
                    None,
                    false,
                )
                .unwrap();
                let rail = exact_blend_rail_point(
                    EvaluationAdmission::Standard,
                    [&geometry[0], &geometry[1]],
                    side,
                    2.0,
                    &SmoothChart::of(&chart).unwrap(),
                    0.5,
                );
                close(rail.unwrap().get(), contact);
            }

            for toward_cone in [5.0, 1.0, 0.3] {
                let arm = Vector3::new(0.0, 1.0, 0.0) - outward.scale(toward_cone);
                let arm = unit(arm).unwrap();
                let on_ball = center.translated(arm, 2.0);
                let (foot, normal) =
                    super::closest_on_blend(&mut supports(&geometry), 2.0, on_ball, along)
                        .unwrap()
                        .unwrap();
                close(foot, on_ball);
                assert!((normal - arm).norm() < 1.0e-9);
            }
        }
    }

    #[test]
    fn a_ball_is_on_the_side_of_its_support_on_which_its_point_is() {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let across = Vector3::new(0.0, 1.0, 0.0);
        for normal in [up, up.scale(-1.0)] {
            let geometry = [normal, across].map(|normal| {
                let plane = PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    normal,
                    Vector3::new(1.0, 0.0, 0.0),
                );
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane.unwrap()))
            });
            let center = Point3::new(0.0, 2.0, 2.0);
            for (y, z) in [(-1.0, -5.0), (-1.0, -1.0), (-5.0, -1.0)] {
                let arm = unit(Vector3::new(0.0, y, z)).unwrap();
                let on_ball = center.translated(arm, 2.0);
                let (foot, _) = super::closest_on_blend(
                    &mut supports(&geometry),
                    2.0,
                    on_ball,
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap()
                .unwrap();
                assert!(
                    distance(foot, on_ball) < 1.0e-9,
                    "{normal:?} {arm:?}: {foot:?}"
                );
            }
        }
    }

    #[test]
    fn an_intersection_stays_on_the_nappe_of_the_curve() {
        let geometry = cone_and_plane(std::f64::consts::FRAC_PI_3);
        let (point, tangent) = super::surface_intersection_point_near(
            EvaluationAdmission::Standard,
            [&geometry[0], &geometry[1]],
            Point3::new(4.0, 2.0, -0.5),
            Point3::new(0.0, 2.0, 7.0),
        )
        .unwrap()
        .unwrap();
        assert!((point.z - ((point.x * point.x + 4.0) / 3.0).sqrt()).abs() < 1.0e-9);
        let along = unit(Vector3::new(3.0 * point.z, 0.0, point.x)).unwrap();
        assert!(tangent.cross(along).norm() < 1.0e-9);
    }

    #[test]
    fn the_tangent_on_an_elliptic_cone_is_that_of_its_section() {
        let cone = ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
            0.5,
            0.3,
        );
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let geometry = [
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone.unwrap())),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane.unwrap())),
        ];
        let size = 10.0 + 5.0 * 0.3_f64.tan();
        for angle in [0.0_f64, 0.7, 1.9, 4.0] {
            let (sine, cosine) = angle.sin_cos();
            let on_section = Point3::new(size * cosine, 0.5 * size * sine, 5.0);
            let seed = on_section.translated(Vector3::new(0.01, -0.02, 0.03), 1.0);
            let (point, tangent) = super::surface_intersection_point_near(
                EvaluationAdmission::Standard,
                [&geometry[0], &geometry[1]],
                seed,
                seed,
            )
            .unwrap()
            .unwrap();
            assert!(((point.x / size).hypot(2.0 * point.y / size) - 1.0).abs() < 1.0e-10);
            assert!((point.z - 5.0).abs() < 1.0e-9);
            let along = unit(Vector3::new(-4.0 * point.y, point.x, 0.0)).unwrap();
            assert!(tangent.cross(along).norm() < 1.0e-9, "{angle}: {tangent:?}");
        }
    }

    #[test]
    fn a_section_memo_solves_each_section_once_and_keeps_no_failure() {
        use super::{memoized_section, with_section_memo, RollingBallSection};
        use crate::geometry::blends::{BlendCrossSection, BlendRadiusLaw};
        use crate::geometry::surface_payloads::BlendSurfacePayload;
        use std::cell::Cell;

        let payload = BlendSurfacePayload::try_new(
            [None, None],
            None,
            BlendRadiusLaw::Constant {
                signed_radius: crate::scalar::Length::new(2.0).unwrap(),
            },
            BlendCrossSection::Circular,
            None,
        )
        .unwrap();
        let solves = Cell::new(0_usize);
        let solve = |u: f64| {
            solves.set(solves.get() + 1);
            Ok(Some(RollingBallSection {
                center: Point3::new(u, 0.0, 0.0),
                contacts: [Point3::new(u, 1.0, 0.0), Point3::new(u, 0.0, 1.0)],
            }))
        };
        let center = |u: f64| {
            memoized_section(|memo| &mut memo.fixed, &payload, u, || solve(u))
                .unwrap()
                .unwrap()
                .center
        };

        assert_eq!(center(0.5).x, 0.5);
        assert_eq!(center(0.5).x, 0.5);
        assert_eq!(solves.get(), 2, "no scope keeps no section");
        with_section_memo(|| {
            assert_eq!(center(0.5).x, 0.5);
            assert_eq!(center(0.5).x, 0.5);
            assert_eq!(center(0.75).x, 0.75);
            let refused = memoized_section(
                |memo| &mut memo.fixed,
                &payload,
                0.25,
                || Err(super::EvaluationFailure::WorkExhausted),
            );
            assert!(refused.is_err());
            assert_eq!(center(0.25).x, 0.25, "a failure is solved again");
        });
        assert_eq!(solves.get(), 5);
        assert_eq!(center(0.5).x, 0.5);
        assert_eq!(solves.get(), 6, "a closed scope drops its sections");
    }

    #[test]
    fn smooth_chart_passes_through_its_nodes_without_a_kink() {
        let parameters = [0.0, 1.0, 3.0];
        let points = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(3.0, 1.0, 1.0),
        ];
        let chart = SmoothChart::new(&parameters, &points).unwrap();
        for (parameter, expected) in parameters.into_iter().zip(points) {
            let (point, _) = chart.sample(parameter);
            assert!(distance(point, expected) < 1.0e-12);
        }

        let slope = |u: f64| chart.sample(u).1;
        let (before, after) = (slope(1.0 - 1.0e-9), slope(1.0 + 1.0e-9));
        let jump = Vector3::new(before.x - after.x, before.y - after.y, before.z - after.z);
        assert!(jump.norm() < 1.0e-6);

        let step = 1.0e-5;
        let (low, middle, high) = (slope(1.0 - step), slope(1.0), slope(1.0 + step));
        assert!(((middle.x - low.x) - (high.x - middle.x)).abs() < 1.0e-7);
        assert!(((middle.y - low.y) - (high.y - middle.y)).abs() < 1.0e-7);
        assert!(SmoothChart::new(&[0.0, 0.0], &points[..2]).is_none());
    }

    #[test]
    fn closest_nurbs_point_respects_evaluable_domain_on_unclamped_surface() {
        let surface = NurbsSurface::new(
            NurbsSurfaceAxis::new(1, vec![-10.0, 0.0, 1.0, 10.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::Polynomial {
                rows: vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                ],
            },
            false,
        )
        .unwrap();
        let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface));
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &geometry else {
            panic!("unexpected branch");
        };
        let (foot, parameters) = closest_nurbs_point(
            EvaluationAdmission::Standard,
            &geometry,
            nurbs,
            Point3::new(10.0, 0.5, 0.0),
            Some([0.5, 0.5]),
        )
        .unwrap()
        .expect("unclamped surface foot should settle at evaluable boundary");
        assert!((parameters[0] - 1.0).abs() < 1.0e-9, "{parameters:?}");
        assert!(distance(foot, Point3::new(1.0, 0.5, 0.0)) < 1.0e-9);
    }

    #[test]
    fn closest_nurbs_point_crosses_periodic_seam_and_slides_along_corner() {
        let q = std::f64::consts::FRAC_PI_2;
        let tau = std::f64::consts::TAU;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let ring = [
            (10.0, 0.0, 1.0),
            (10.0, 10.0, w),
            (0.0, 10.0, 1.0),
            (-10.0, 10.0, w),
            (-10.0, 0.0, 1.0),
            (-10.0, -10.0, w),
            (0.0, -10.0, 1.0),
            (10.0, -10.0, w),
            (10.0, 0.0, 1.0),
        ];
        let rows = ring
            .iter()
            .map(|&(x, y, _)| vec![Point3::new(x, y, 0.0), Point3::new(x, y, 5.0)])
            .collect();
        let weights = ring.iter().map(|&(_, _, wt)| vec![wt, wt]).collect();
        let periodic = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(
                2,
                vec![
                    0.0,
                    0.0,
                    0.0,
                    q,
                    q,
                    2.0 * q,
                    2.0 * q,
                    3.0 * q,
                    3.0 * q,
                    tau,
                    tau,
                    tau,
                ],
                true,
            ),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            crate::geometry::nurbs::NurbsSurfaceLanes::new(rows, Some(weights)),
            false,
        )
        .unwrap();
        let target = crate::eval::decode::nurbs_surface_point(
            EvaluationAdmission::Standard,
            &periodic,
            tau - 0.1,
            0.5,
        )
        .unwrap()
        .get();
        let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(periodic));
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &geometry else {
            panic!("unexpected branch");
        };
        let (foot, parameters) = closest_nurbs_point(
            EvaluationAdmission::Standard,
            &geometry,
            nurbs,
            target,
            Some([0.05, 0.5]),
        )
        .unwrap()
        .expect("periodic seam foot");
        assert!(
            distance(foot, target) < 1.0e-9,
            "foot={foot:?} target={target:?} params={parameters:?}"
        );
        assert!(
            parameters[0] > std::f64::consts::PI,
            "expected wrapped u near TAU - 0.1, got {}",
            parameters[0]
        );

        let skew = NurbsSurface::new(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::Polynomial {
                rows: vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.8, 0.6, 0.0)],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.8, 0.6, 0.0)],
                ],
            },
            false,
        )
        .unwrap();
        let skew_geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(skew));
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(skew_nurbs)) = &skew_geometry
        else {
            panic!("unexpected branch");
        };
        let (_, skew_params) = closest_nurbs_point(
            EvaluationAdmission::Standard,
            &skew_geometry,
            skew_nurbs,
            Point3::new(1.9, 0.3, 0.0),
            Some([0.5, 0.5]),
        )
        .unwrap()
        .expect("skew boundary foot");
        assert!(
            (skew_params[0] - 1.0).abs() < 1.0e-9 && (skew_params[1] - 0.9).abs() < 1.0e-9,
            "expected (1.0, 0.9), got {skew_params:?}"
        );
    }

    #[test]
    fn support_geometry_unwraps_stacked_offsets_over_linear_sweep() {
        use crate::document::CadIr;
        use crate::geometry::analytic::LineCurve;
        use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use crate::geometry::surface_payloads::{
            LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
        };
        use crate::geometry::{Curve, CurveGeometry, ProceduralSurface, Surface};
        use crate::ids::ProceduralSurfaceId;
        use crate::index::ModelIndex;
        use crate::scalar::FiniteReal;

        let mut ir = CadIr::empty();
        let directrix = CurveId::mint("test:ir:curve#directrix").unwrap();
        ir.geometry.curves.push(Curve::new(
            directrix.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                    .unwrap(),
            )),
        ));
        let sweep_id = SurfaceId::mint("test:ir:surface#sweep").unwrap();
        let sweep_proc = ProceduralSurfaceId::mint("test:ir:proc#sweep").unwrap();
        ir.geometry.surfaces.push(Surface::new(
            sweep_id.clone(),
            SurfaceGeometry::Procedural {
                construction: sweep_proc.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            sweep_proc,
            ProceduralSurfaceDefinition::LinearSweep(
                LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(0.0, 0.0, 1.0))
                    .unwrap(),
            ),
            None,
        ));
        let inner_id = SurfaceId::mint("test:ir:surface#offset-1").unwrap();
        let inner_proc = ProceduralSurfaceId::mint("test:ir:proc#offset-1").unwrap();
        ir.geometry.surfaces.push(Surface::new(
            inner_id.clone(),
            SurfaceGeometry::Procedural {
                construction: inner_proc.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            inner_proc,
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                sweep_id,
                FiniteReal::new(0.5).unwrap(),
            )),
            None,
        ));
        let outer_id = SurfaceId::mint("test:ir:surface#offset-2").unwrap();
        let outer_proc = ProceduralSurfaceId::mint("test:ir:proc#offset-2").unwrap();
        ir.geometry.surfaces.push(Surface::new(
            outer_id.clone(),
            SurfaceGeometry::Procedural {
                construction: outer_proc.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            outer_proc,
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                inner_id,
                FiniteReal::new(1.0).unwrap(),
            )),
            None,
        ));
        let index = ModelIndex::new_model_only(&ir);
        let support =
            super::support_geometry(EvaluationAdmission::Standard, &index, &outer_id).unwrap();
        match support {
            super::SectionSupport::Sweep { distance, .. } => {
                assert!(
                    (distance - 1.5).abs() < 1.0e-12,
                    "expected total offset 1.5, got {distance}"
                );
            }
            _ => panic!("expected 2-layer stacked offset over LinearSweep to unwrap to Sweep"),
        }
    }

    #[test]
    fn section_between_parallel_planes_steps_from_an_off_center_seed() {
        let radius = 5.0;
        let bottom = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let top = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 2.0 * radius),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let supports = [&bottom, &top];
        let seed = Point3::new(3.0, 4.0, radius + 1.0e-8);
        let section = rolling_ball_section(
            |side, point| Ok(supports[side].nearest_point(point).map(FinitePoint3::get)),
            seed,
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .unwrap()
        .expect("parallel planes at distance 2r have a rolling-ball section");
        assert!((section.center.z - radius).abs() < 1.0e-9);
    }

    #[test]
    fn section_between_planes_far_from_the_origin_settles() {
        let shift = 2.0e6;
        let origin = Point3::new(shift, -shift, shift);
        let first_normal = unit(Vector3::new(1.0, 2.0, 2.0)).unwrap();
        let second_normal = unit(Vector3::new(-2.0, 1.0, 2.0)).unwrap();
        let first_plane = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                origin,
                first_normal,
                unit(Vector3::new(2.0, -1.0, 0.0)).unwrap(),
            )
            .unwrap(),
        );
        let second_plane = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                origin,
                second_normal,
                unit(Vector3::new(1.0, 2.0, 0.0)).unwrap(),
            )
            .unwrap(),
        );
        let supports = [&first_plane, &second_plane];
        let tangent = unit(first_normal.cross(second_normal)).unwrap();
        let radius = 5.0;
        let seed = super::offset(
            origin,
            &[(radius + 0.5, first_normal), (radius - 0.5, second_normal)],
        );
        let section = rolling_ball_section(
            |side, point| Ok(supports[side].nearest_point(point).map(FinitePoint3::get)),
            seed,
            tangent,
            radius,
        )
        .unwrap()
        .expect("planes far from origin still have a rolling-ball section");
        for contact in section.contacts {
            assert!((distance(section.center, contact) - radius).abs() < 1.0e-6);
        }
    }

    #[test]
    fn section_between_parallel_planes_bounds_plane_step_for_nearly_normal_seed_tangent() {
        let radius = 5.0;
        let bottom = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let top = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 2.0 * radius),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let supports = [&bottom, &top];
        let seed = Point3::new(3.0, 4.0, radius + 1.0e-8);
        let nearly_normal = unit(Vector3::new(1.0e-11, 0.0, 1.0)).unwrap();
        let section = rolling_ball_section(
            |side, point| Ok(supports[side].nearest_point(point).map(FinitePoint3::get)),
            seed,
            nearly_normal,
            radius,
        )
        .unwrap()
        .expect("nearly normal seed tangent must still settle cleanly");
        assert!(section.center.is_finite());
        assert!((section.center.z - radius).abs() < 1.0e-9);
        assert!((section.center.x - seed.x).abs() <= radius);
    }

    #[test]
    fn foot_and_normal_reuses_surface_foot_partials_without_extra_work() {
        use cadmpeg_core::decode::WorkBudget;

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let [_, wall] = plane_and_nurbs_wall();
        let point = Point3::new(1.0, 0.2, 0.3);
        let run = |with_normal: bool| {
            let budget = WorkBudget::new(100_000);
            let result =
                EvaluationAdmission::Decode(&ctx).within_work_slice(&budget, |admission| {
                    let mut support = Support::new(admission, &wall);
                    if with_normal {
                        support
                            .foot_and_normal(point)
                            .map(|found| (found, support.parameters))
                    } else {
                        support.closest_foot(point).map(|found| {
                            (
                                found.map(|p| (p, Vector3::new(0.0, 0.0, 0.0))),
                                support.parameters,
                            )
                        })
                    }
                });
            (result.unwrap(), budget.consumed())
        };
        let ((foot_only, uv_only), work_foot_only) = run(false);
        let ((foot_with_normal, uv_with_normal), work_with_normal) = run(true);
        let (foot_pt, normal) = foot_with_normal.expect("foot and normal");
        assert_eq!(Some(foot_pt), foot_only.map(|(p, _)| p));
        assert_eq!(uv_with_normal, uv_only);
        assert_eq!(work_with_normal, work_foot_only);
        let [u, v] = uv_with_normal.expect("surface parameters");
        let [du, dv] = crate::eval::decode::Scratch::evaluate_solved(
            EvaluationAdmission::Standard,
            wall.solved(),
            |scratch, geometry| crate::eval::surface_first_order_solved(scratch, geometry, u, v),
        )
        .unwrap()
        .first
        .unwrap()
        .map(crate::scalar::FiniteVector3::get);
        let expected = unit(du.cross(dv)).expect("unit normal");
        assert_eq!(normal, expected);
    }
}
