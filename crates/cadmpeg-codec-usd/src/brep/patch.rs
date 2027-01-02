// SPDX-License-Identifier: Apache-2.0
//! The bounded faces of a `NurbsPatch` prim (spec §14): the trim loops of
//! the patch, or the four sides of its parameter range.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::rings::{
    loop_crosses_itself, loop_lies_inside, loops_cross, polygon_sides,
};
use cadmpeg_ir::numeric::planar::{bounds, polygon_area_twice};
use cadmpeg_ir::scalar::FiniteReal;

use super::lift::lifted;
use super::nurbs::Nurbs;
use super::{
    Brep, Catalog, EdgeRecord, FaceRecord, Form, LoopRecord, NurbsCurveRecord, NurbsSurfaceRecord,
    OrientedEdgeRecord, PoleRecord, ShellRecord, DEFAULT_TOLERANCE,
};
use crate::schema::patch::{PatchData, TrimCurve};

const LOOP_CLOSURE: f64 = 1e-6;
const RANGE_SLACK: f64 = 1e-9;
/// The chord error of a sampled trim curve, as a part of its size.
const CHORD_ERROR: f64 = 1e-3;
// resource-cap: MAX_TRIM_CHORDS = 2
const MAX_TRIM_CHORDS: usize = 4096;
const SEAM_SAMPLES: usize = 8;
// resource-cap: MAX_TRIM_CURVES = 2
const MAX_TRIM_CURVES: usize = 4096;

type Uv = [f64; 2];

#[derive(Debug)]
pub(crate) struct Bounded {
    pub(crate) brep: Brep,
    pub(crate) trims: Trims,
    pub(crate) range_ignored: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Trims {
    Absent,
    Read {
        region_assumed: bool,
        /// The crossing holes that the faces stand without.
        holes_left_out: usize,
    },
    Dropped(String),
}

fn surface(patch: &PatchData) -> Result<NurbsSurfaceRecord, String> {
    let u_count = patch.rows.len();
    let v_count = patch.rows.first().map_or(0, Vec::len);
    let points: Vec<[f64; 3]> = patch.rows.iter().flatten().copied().collect();
    let weights: Vec<f64> = match &patch.weights {
        Some(rows) => rows.iter().flatten().copied().collect(),
        None => points.iter().map(|_| 1.0).collect(),
    };
    let ordered = |knots: &[f64]| {
        knots.iter().all(|knot| knot.is_finite()) && knots.windows(2).all(|pair| pair[0] <= pair[1])
    };
    if Some(points.len()) != u_count.checked_mul(v_count)
        || weights.len() != points.len()
        || !points.iter().flatten().all(|value| value.is_finite())
        || !weights
            .iter()
            .all(|weight| weight.is_finite() && *weight > 0.0)
        || !ordered(&patch.u_knots)
        || !ordered(&patch.v_knots)
    {
        return Err("the surface is not finite and ordered".to_owned());
    }
    let order = |degree: u32| {
        usize::try_from(degree)
            .ok()
            .and_then(|degree| degree.checked_add(1))
    };
    Ok(NurbsSurfaceRecord {
        u_order: order(patch.u_degree).ok_or("the u degree overflows")?,
        v_order: order(patch.v_degree).ok_or("the v degree overflows")?,
        u_count,
        v_count,
        u_form: Form::Open,
        v_form: Form::Open,
        points,
        weights,
        u_knots: patch.u_knots.clone(),
        v_knots: patch.v_knots.clone(),
    })
}

fn segment(a: Uv, b: Uv) -> Nurbs<2> {
    Nurbs {
        degree: 1,
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![a, b],
        weights: vec![1.0, 1.0],
    }
}

/// The sides of `range`, counterclockwise from `(u0, v0)`.
fn natural_loop(range: [Uv; 2]) -> Vec<Nurbs<2>> {
    let corners = super::convert::natural_corners(range);
    (0..4)
        .map(|side| {
            segment(
                corners[side],
                corners[side.checked_add(1).map_or(0, |n| n % 4)],
            )
        })
        .collect()
}

fn size([u, v]: [Uv; 2]) -> f64 {
    (u[1] - u[0]).max(v[1] - v[0])
}

fn trim_curve(curve: &TrimCurve) -> Result<Nurbs<2>, String> {
    let degree = usize::try_from(curve.degree).map_err(|_| "a trim degree overflows")?;
    if degree == 0 {
        return Err("a trim curve has degree zero".to_owned());
    }
    if !curve.knots.iter().all(|knot| knot.is_finite())
        || !curve.knots.windows(2).all(|pair| pair[0] <= pair[1])
    {
        return Err("the knots of a trim curve are not finite and ordered".to_owned());
    }
    if !curve.points.iter().flatten().all(|value| value.is_finite())
        || !curve
            .weights
            .iter()
            .all(|weight| weight.is_finite() && *weight > 0.0)
    {
        return Err(
            "a trim curve has a point or weight that is not finite and positive".to_owned(),
        );
    }
    let nurbs = Nurbs {
        degree,
        knots: curve.knots.clone(),
        points: curve.points.clone(),
        weights: curve.weights.clone(),
    };
    let domain = nurbs
        .domain()
        .filter(|[low, high]| low < high)
        .ok_or("a trim curve has an empty domain")?;
    match curve.range {
        None => Ok(nurbs),
        Some(range) if range == domain => Ok(nurbs),
        Some([low, high]) => {
            let slack = RANGE_SLACK * (domain[1] - domain[0]);
            if !(low < high && domain[0] - slack <= low && high <= domain[1] + slack) {
                return Err("a trim range does not lie in the domain of its curve".to_owned());
            }
            nurbs
                .segment(low.max(domain[0]), high.min(domain[1]))
                .ok_or_else(|| "a trim range does not select a part of its curve".to_owned())
        }
    }
}

/// The starts of chords of `curve`, and the farthest that the curve leaves
/// them. No point for a curve that has no bounded chords.
fn chords(curve: &Nurbs<2>) -> (Vec<Uv>, f64) {
    let [low, high] = bounds(&curve.points);
    let error = CHORD_ERROR * (high[0] - low[0]).max(high[1] - low[1]);
    let chords = u32::try_from(curve.degree)
        .ok()
        .and_then(|degree| {
            PcurveNurbs::from_lanes(
                degree,
                curve.knots.clone(),
                curve.points.iter().copied().map(Point2::from).collect(),
                Some(curve.weights.clone()),
                false,
            )
            .ok()
        })
        .and_then(|curve| PlanarSpans::of_period(&curve))
        .and_then(|spans| spans.chords(None, error, MAX_TRIM_CHORDS))
        .unwrap_or_default();
    let points = chords
        .iter()
        .map(|((from, _), _)| [from.u, from.v])
        .collect();
    (
        points,
        chords.iter().map(|(_, off)| *off).fold(0.0, f64::max),
    )
}

fn samples(curve: &Nurbs<2>) -> Vec<Uv> {
    chords(curve).0
}

fn start(curve: &Nurbs<2>) -> Option<Uv> {
    curve.point_at(curve.domain()?[0])
}

fn end(curve: &Nurbs<2>) -> Option<Uv> {
    curve.point_at(curve.domain()?[1])
}

/// Whether `loops` can trim a patch whose parameter range is `range`: each
/// curve is in the range, and each loop closes.
pub(crate) fn check_trims(loops: &[Vec<Nurbs<2>>], range: [Uv; 2]) -> Result<(), String> {
    let slack = RANGE_SLACK * size(range);
    let closure = LOOP_CLOSURE * size(range);
    if loops.iter().map(Vec::len).sum::<usize>() > MAX_TRIM_CURVES {
        return Err(format!(
            "the patch has more than {MAX_TRIM_CURVES} trim curves"
        ));
    }
    if loops.is_empty() {
        return Err("the trim loops hold no curve".to_owned());
    }
    for (index, curves) in loops.iter().enumerate() {
        let inside = curves.iter().flat_map(samples).all(|point| {
            (0..2).all(|axis| {
                range[axis][0] - slack <= point[axis] && point[axis] <= range[axis][1] + slack
            })
        });
        if !inside {
            return Err("a trim curve leaves the parameter range of the patch".to_owned());
        }
        for (position, curve) in curves.iter().enumerate() {
            let next_pos = position
                .checked_add(1)
                .and_then(|next| next.checked_rem(curves.len()))
                .ok_or_else(|| "trim loop index overflows".to_owned())?;
            let next = curves
                .get(next_pos)
                .ok_or_else(|| format!("trim loop {index} has no next curve"))?;
            let (Some(a), Some(b)) = (end(curve), start(next)) else {
                return Err(format!("trim loop {index} has a curve with no ends"));
            };
            if (a[0] - b[0]).portable_hypot(a[1] - b[1]) > closure {
                return Err(format!("trim loop {index} does not close"));
            }
        }
    }
    Ok(())
}

fn trim_loops(patch: &PatchData, range: [Uv; 2]) -> Result<Vec<Vec<Nurbs<2>>>, String> {
    let loops = patch
        .trims
        .iter()
        .filter(|curves| !curves.is_empty())
        .map(|curves| curves.iter().map(trim_curve).collect())
        .collect::<Result<Vec<Vec<_>>, String>>()?;
    check_trims(&loops, range)?;
    Ok(loops)
}

fn area(polygon: &[Uv]) -> f64 {
    polygon_area_twice(polygon).map_or(f64::NAN, FiniteReal::get)
}

/// Twice the signed area that the closed loop `curves` encloses in
/// parameter space: positive when the loop runs counterclockwise.
pub(crate) fn winding(curves: &[Nurbs<2>]) -> f64 {
    let polygon: Vec<Uv> = curves.iter().flat_map(samples).collect();
    area(&polygon)
}

pub(crate) fn reversed_loop(curves: &[Nurbs<2>]) -> Option<Vec<Nurbs<2>>> {
    curves.iter().rev().map(Nurbs::reversed).collect()
}

/// The nesting of closed `polygons`, none of them empty, in a parameter
/// plane that repeats with `periods`. Two polygons can touch within
/// `contact`.
pub(crate) fn nesting(
    polygons: &[Vec<Uv>],
    contact: f64,
    periods: [Option<f64>; 2],
) -> Result<Nesting, cadmpeg_ir::math::period::LiftError> {
    Nesting::try_new(polygons.len(), |outer, inner| {
        let boundary = polygon_sides(&corners(&polygons[outer]));
        let polygon = &polygons[inner];
        // A point where the two loops do not touch.
        let probe = polygon
            .iter()
            .zip(polygon.iter().cycle().skip(1))
            .map(|(a, b)| [f64::midpoint(a[0], b[0]), f64::midpoint(a[1], b[1])])
            .find(|&point| {
                boundary
                    .iter()
                    .all(|side| side.distance(point.into()) > contact)
            });
        probe.map_or(Ok(false), |probe| {
            cadmpeg_ir::numeric::planar::encloses_periodic(&polygons[outer], probe, periods)
        })
    })
}

type FaceLoops = Vec<Vec<Nurbs<2>>>;

/// The loops to leave out because they cross: holes, without which the face
/// that holds them stands. Refuses a crossing that no face stands without.
/// `contact` is the most by which two sides can differ from their curves.
fn crossing_holes(polygons: &[Vec<Uv>], contact: f64) -> Result<Vec<usize>, String> {
    let sides: Vec<_> = polygons
        .iter()
        .map(|polygon| polygon_sides(&corners(polygon)))
        .collect();
    let holder = |hole: usize, other: usize| {
        (0..sides.len()).any(|outer| {
            outer != hole
                && outer != other
                && loop_lies_inside(&sides[hole], &sides[outer], contact)
                && loop_lies_inside(&sides[other], &sides[outer], contact)
        })
    };
    let mut left_out = std::collections::BTreeSet::new();
    for (index, loop_) in sides.iter().enumerate() {
        if loop_crosses_itself(loop_, contact) {
            if !holder(index, index) {
                return Err(format!("trim loop {index} crosses itself"));
            }
            left_out.insert(index);
        }
        for (other, met) in sides[..index].iter().enumerate() {
            if loops_cross(loop_, met, contact) {
                if !holder(index, other) {
                    return Err(format!("trim loop {index} crosses another trim loop"));
                }
                left_out.extend([index, other]);
            }
        }
    }
    Ok(left_out.into_iter().collect())
}

/// The corners of a sampled loop, with one corner at each joint of two curves.
fn corners(polygon: &[Uv]) -> Vec<Point2> {
    let [low, high] = bounds(polygon);
    let near = LOOP_CLOSURE * (high[0] - low[0]).max(high[1] - low[1]);
    let same = |a: Point2, b: Point2| (a.u - b.u).portable_hypot(a.v - b.v) <= near;
    let mut corners: Vec<Point2> = polygon.iter().map(|&point| point.into()).collect();
    corners.dedup_by(|a, b| same(*a, *b));
    if matches!(corners[..], [first, .., last] if same(first, last)) {
        corners.pop();
    }
    corners
}

/// The faces that `loops` bound by the even-odd rule: each loop at an even
/// nesting depth is the outer loop of a face, and each loop at an odd depth
/// an inner loop of the face of the loop that holds it. Each loop is
/// directed counterclockwise about the face normal when outer and clockwise
/// when inner. Returns whether an authored direction disagrees.
fn faces(
    mut loops: Vec<Vec<Nurbs<2>>>,
    same_sense: bool,
) -> Result<(Vec<FaceLoops>, bool, usize), String> {
    let sampled: Vec<(Vec<Uv>, f64)> = loops
        .iter()
        .map(|curves| {
            curves.iter().map(chords).fold(
                (Vec::new(), 0.0_f64),
                |(mut polygon, error), (points, off)| {
                    polygon.extend(points);
                    (polygon, error.max(off))
                },
            )
        })
        .collect();
    let contact = sampled.iter().map(|(_, off)| *off).fold(0.0, f64::max);
    let mut polygons: Vec<Vec<Uv>> = sampled.into_iter().map(|(polygon, _)| polygon).collect();
    let mut areas: Vec<f64> = polygons.iter().map(|polygon| area(polygon)).collect();
    if let Some(index) = areas
        .iter()
        .position(|area| area.abs().partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater))
    {
        return Err(format!("trim loop {index} encloses no area"));
    }
    let left_out = crossing_holes(&polygons, 2.0 * contact)?;
    for &index in left_out.iter().rev() {
        loops.remove(index);
        polygons.remove(index);
        areas.remove(index);
    }
    let nesting = nesting(&polygons, contact, [None; 2])
        .map_err(|_| "trim loop nesting exceeded periodic lift limits".to_owned())?;
    let groups: Vec<(usize, &[usize])> = nesting.alternating().collect();
    let mut is_outer: Vec<Option<bool>> = vec![None; loops.len()];
    for &(outer, holes) in &groups {
        is_outer[outer] = Some(true);
        for &hole in holes {
            is_outer[hole] = Some(false);
        }
    }
    if is_outer.iter().any(Option::is_none) {
        return Err("a trim hole has no holding outer loop".to_owned());
    }
    let mut assumed = false;
    let mut oriented = Vec::with_capacity(loops.len());
    for (index, curves) in loops.into_iter().enumerate() {
        let outer = is_outer[index].unwrap_or(false);
        assumed |= (areas[index] > 0.0) != outer;
        let positive = outer == same_sense;
        oriented.push(if (areas[index] > 0.0) == positive {
            curves
        } else {
            reversed_loop(&curves).ok_or("a trim curve does not reverse")?
        });
    }
    let faces: Vec<FaceLoops> = groups
        .into_iter()
        .map(|(outer, holes)| {
            std::iter::once(outer)
                .chain(holes.iter().copied())
                .map(|loop_| oriented[loop_].clone())
                .collect()
        })
        .collect();
    Ok((faces, assumed, left_out.len()))
}

struct Builder<'a> {
    surface: &'a NurbsSurfaceRecord,
    brep: Brep,
    grid: PointGrid<[f64; 3], 3>,
}

pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3)
        .map(|axis| (a[axis] - b[axis]).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn midpoint(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|axis| f64::midpoint(a[axis], b[axis]))
}

fn record<const N: usize>(curve: &Nurbs<N>) -> Option<NurbsCurveRecord<N>> {
    Some(NurbsCurveRecord {
        order: curve.degree.checked_add(1)?,
        points: curve.points.clone(),
        weights: curve.weights.clone(),
        knots: curve.knots.clone(),
        form: Form::Open,
    })
}

fn first_point(curve: &NurbsCurveRecord<3>) -> Option<[f64; 3]> {
    curve.points.first().copied()
}

fn last_point(curve: &NurbsCurveRecord<3>) -> Option<[f64; 3]> {
    curve.points.last().copied()
}

impl Builder<'_> {
    fn vertex(&mut self, point: [f64; 3]) -> usize {
        let id = self.grid.weld(point);
        if id == self.brep.vertices.len() {
            self.brep.vertices.push(point);
        }
        id
    }

    fn opposite(&self, known: &NurbsCurveRecord<3>, curve: &NurbsCurveRecord<3>) -> bool {
        let (Some(known), Some(curve)) = (Nurbs::from_record(known), Nurbs::from_record(curve))
        else {
            return false;
        };
        let near = |from: &Nurbs<3>, onto: &Nurbs<3>| -> Option<Vec<f64>> {
            let [low, high] = from.domain()?;
            let count = f64_from_index(SEAM_SAMPLES)?;
            (1..SEAM_SAMPLES)
                .map(|index| {
                    let t =
                        cadmpeg_ir::scalar::interpolate(low, high, f64_from_index(index)? / count)?
                            .get();
                    let point = from.point_at(t)?;
                    let nearest = onto.nearest(point)?;
                    (distance(onto.point_at(nearest)?, point) <= self.brep.tolerance)
                        .then_some(nearest)
                })
                .collect()
        };
        let (Some(along), Some(_)) = (near(&curve, &known), near(&known, &curve)) else {
            return false;
        };
        along.windows(2).all(|pair| pair[1] < pair[0])
    }

    fn add_loop(
        &mut self,
        curves: &[Nurbs<2>],
        edges: &mut std::collections::HashMap<[usize; 2], Vec<usize>>,
    ) -> Result<usize, String> {
        let spaces = curves
            .iter()
            .map(|curve| lifted(self.surface, curve))
            .collect::<Option<Vec<_>>>()
            .ok_or("a boundary curve has no exact space curve within the degree limit")?;
        let count = spaces.len();
        let mut joints = Vec::with_capacity(count);
        let mut gaps = Vec::with_capacity(count);
        for index in 0..count {
            let prev = index
                .checked_add(count)
                .and_then(|sum| sum.checked_sub(1))
                .and_then(|prev| prev.checked_rem(count))
                .ok_or("loop index overflow")?;
            let before = last_point(&spaces[prev]).ok_or("no end")?;
            let after = first_point(&spaces[index]).ok_or("no start")?;
            joints.push(self.vertex(midpoint(before, after)));
            gaps.push(distance(before, after));
        }
        let mut oriented = Vec::new();
        let mut poles: Vec<(Option<usize>, usize, usize)> = Vec::new();
        for (index, (curve, space)) in curves.iter().zip(&spaces).enumerate() {
            let pcurve_id = self.brep.nurbs_pcurves.len();
            self.brep
                .nurbs_pcurves
                .push(record(curve).ok_or("a trim curve order overflows")?);
            let pcurve = (Catalog::Nurbs, pcurve_id);
            let next_index = index
                .checked_add(1)
                .and_then(|next| next.checked_rem(count))
                .ok_or("loop index overflow")?;
            let [from, to] = [joints[index], joints[next_index]];
            if space.collapsed(self.brep.tolerance) {
                poles.push((oriented.len().checked_sub(1), from, pcurve.1));
                continue;
            }
            let seam = edges
                .get(&[to, from])
                .into_iter()
                .flatten()
                .copied()
                .find(|edge| {
                    let record = &self.brep.edges[*edge];
                    record.vertices == [to, from]
                        && record.curve.is_some_and(|(_, known)| {
                            self.opposite(&self.brep.nurbs_curves[known], space)
                        })
                });
            let edge = match seam {
                Some(edge) => edge,
                None => {
                    let [low, high] = [
                        *space
                            .order
                            .checked_sub(1)
                            .and_then(|at| space.knots.get(at))
                            .ok_or("no domain")?,
                        *space.knots.get(space.points.len()).ok_or("no domain")?,
                    ];
                    let gap = gaps[index].max(gaps[next_index]) / 2.0;
                    let curve_id = self.brep.nurbs_curves.len();
                    self.brep.nurbs_curves.push(space.clone());
                    let edge_id = self.brep.edges.len();
                    self.brep.edges.push(EdgeRecord {
                        vertices: [from, to],
                        curve: Some((Catalog::Nurbs, curve_id)),
                        range: [low, high],
                        same_sense: true,
                        tolerance: (gap > self.brep.tolerance).then_some(gap),
                    });
                    edges.entry([from, to]).or_default().push(edge_id);
                    edge_id
                }
            };
            let oriented_id = self.brep.oriented_edges.len();
            self.brep.oriented_edges.push(OrientedEdgeRecord {
                edge,
                orientation: seam.is_none(),
                pcurve: Some(pcurve),
            });
            oriented.push(oriented_id);
        }
        let loop_record = if oriented.is_empty() {
            LoopRecord {
                oriented_edges: Vec::new(),
                vertex: poles.first().map(|(_, vertex, _)| *vertex),
                poles: Vec::new(),
            }
        } else {
            let last = oriented.len().checked_sub(1).ok_or("empty loop")?;
            LoopRecord {
                poles: poles
                    .into_iter()
                    .map(|(after, vertex, pcurve)| PoleRecord {
                        after: after.unwrap_or(last),
                        vertex,
                        pcurve: Some((Catalog::Nurbs, pcurve)),
                    })
                    .collect(),
                oriented_edges: oriented,
                vertex: None,
            }
        };
        let loop_id = self.brep.loops.len();
        self.brep.loops.push(loop_record);
        Ok(loop_id)
    }
}

fn topology(
    surface: &NurbsSurfaceRecord,
    faces: &[FaceLoops],
    same_sense: bool,
) -> Result<Brep, String> {
    let mut builder = Builder {
        surface,
        brep: Brep {
            nurbs_surfaces: vec![surface.clone()],
            tolerance: DEFAULT_TOLERANCE,
            angle_scale: 1.0,
            valid: true,
            ..Brep::default()
        },
        grid: PointGrid::new(DEFAULT_TOLERANCE),
    };
    for (index, loops) in faces.iter().enumerate() {
        let mut edges = std::collections::HashMap::new();
        let records = loops
            .iter()
            .map(|curves| builder.add_loop(curves, &mut edges))
            .collect::<Result<Vec<_>, _>>()?;
        builder.brep.faces.push(FaceRecord {
            loops: records,
            surface: (Catalog::Nurbs, 0),
            same_sense,
            id: i64::try_from(index).map_err(|_| "too many faces")?,
        });
    }
    builder.brep.shells.push(ShellRecord {
        faces: (0..builder.brep.faces.len()).collect(),
        closed: false,
    });
    Ok(builder.brep)
}

fn parameter_range(
    patch: &PatchData,
    surface: &NurbsSurfaceRecord,
) -> Result<([Uv; 2], bool), String> {
    let domain = super::convert::surface_domain(surface)
        .filter(|[u, v]| u[0] < u[1] && v[0] < v[1])
        .ok_or("the knot domain is empty")?;
    let mut ignored = false;
    let mut range = domain;
    for axis in 0..2 {
        let Some([low, high]) = patch.ranges[axis] else {
            continue;
        };
        if low < high && domain[axis][0] <= low && high <= domain[axis][1] {
            range[axis] = [low, high];
        } else {
            ignored = true;
        }
    }
    Ok((range, ignored))
}

pub(crate) fn bounded(patch: &PatchData) -> Result<Bounded, String> {
    let surface = surface(patch)?;
    let (range, range_ignored) = parameter_range(patch, &surface)?;
    let full_domain = super::convert::surface_domain(&surface) == Some(range);
    let same_sense = !patch.left_handed;
    let natural = || -> Result<Brep, String> {
        if full_domain {
            return super::convert::natural_boundary_brep(&surface, same_sense);
        }
        let (faces, ..) = faces(vec![natural_loop(range)], same_sense)?;
        topology(&surface, &faces, same_sense)
    };
    let trims = if patch.trims_malformed {
        Trims::Dropped("the trim attributes do not describe their curves".to_owned())
    } else if patch.trims.is_empty() {
        Trims::Absent
    } else {
        let trimmed = trim_loops(patch, range).and_then(|loops| {
            let (faces, assumed, left_out) = faces(loops, same_sense)?;
            Ok((topology(&surface, &faces, same_sense)?, assumed, left_out))
        });
        match trimmed {
            Ok((brep, region_assumed, holes_left_out)) => {
                return Ok(Bounded {
                    brep,
                    trims: Trims::Read {
                        region_assumed,
                        holes_left_out,
                    },
                    range_ignored,
                });
            }
            Err(reason) => Trims::Dropped(reason),
        }
    };
    Ok(Bounded {
        brep: natural()?,
        trims,
        range_ignored,
    })
}

#[cfg(test)]
mod tests;
