// SPDX-License-Identifier: Apache-2.0
//! The trimmed parameter domain of a face as polygons with holes.
//!
//! Every loop is oriented so that the face lies on its left. A loop that
//! closes in the parameter plane bounds a polygon or a hole. A loop that
//! closes only after a whole period of one parameter wraps around the
//! carrier; two such loops bound a strip, and one bounds the strip between
//! it and a pole or a domain end. A strip is cut open along a seam that no
//! hole crosses.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::compare::floats_agree;
use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::geometry::periods::{ring_band, RingBand, RING_BAND_RATIO};
use cadmpeg_ir::math::period::whole_periods;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::numeric::planar::encloses;

use crate::plane::{cross, length, signed_area, sub, Uv};
use crate::refusal::Refusal;

const CLOSURE_RATIO: f64 = 1e-6;
const CELL_RATIO: f64 = 1e-6;
const DOMAIN_CONTACT_RATIO: f64 = 1e-3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Node {
    pub(crate) uv: Uv,
    pub(crate) point: Option<Point3>,
    pub(crate) open: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Region {
    pub(crate) outer: Vec<Node>,
    pub(crate) holes: Vec<Vec<Node>>,
}

#[derive(Debug, Clone)]
pub(crate) struct Ring {
    pub(crate) nodes: Vec<Node>,
    pub(crate) closure: Uv,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Frame {
    pub(crate) periods: [Option<f64>; 2],
    pub(crate) domain: Option<[[f64; 2]; 2]>,
    pub(crate) poles: Vec<(Uv, Option<Point3>)>,
    pub(crate) narrow: f64,
}

enum Kind {
    Closed,
    Wrap { axis: usize },
}

fn uvs(nodes: &[Node]) -> Vec<Uv> {
    nodes.iter().map(|node| node.uv).collect()
}

fn kind(ring: &Ring, frame: &Frame) -> Result<Kind, Refusal> {
    let points = uvs(&ring.nodes);
    let extent = (0..2)
        .map(|axis| {
            let low = points
                .iter()
                .map(|uv| uv[axis])
                .fold(f64::INFINITY, f64::min);
            let high = points
                .iter()
                .map(|uv| uv[axis])
                .fold(f64::NEG_INFINITY, f64::max);
            high - low
        })
        .fold(1.0, f64::max);
    let zero = |value: f64, scale: f64| value.abs() <= CLOSURE_RATIO * scale;
    if zero(ring.closure[0], extent) && zero(ring.closure[1], extent) {
        return Ok(Kind::Closed);
    }
    for axis in 0..2 {
        let Some(period) = frame.periods[axis] else {
            continue;
        };
        let turns = (ring.closure[axis] / period).round();
        let other = usize::from(axis == 0);
        if turns != 0.0
            && zero(ring.closure[axis] - turns * period, period)
            && zero(ring.closure[other], extent)
        {
            return Ok(Kind::Wrap { axis });
        }
    }
    Err(Refusal::new(format!(
        "a loop does not close in the parameter plane: it ends ({}, {}) from its start",
        ring.closure[0], ring.closure[1]
    )))
}

fn kind_unless_narrow(ring: &Ring, frame: &Frame) -> Result<Option<Kind>, Refusal> {
    match kind(ring, frame) {
        Ok(kind) => Ok(Some(kind)),
        Err(_) if narrow(ring, frame) => Ok(None),
        Err(refusal) => Err(refusal),
    }
}

fn narrow(ring: &Ring, frame: &Frame) -> bool {
    let Some(points) = ring
        .nodes
        .iter()
        .map(|node| node.point)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let Some(&first) = points.first() else {
        return false;
    };
    let mut twice_area = [0.0_f64; 3];
    let mut perimeter = 0.0_f64;
    for (at, &point) in points.iter().enumerate() {
        let next_idx = if let Some(n) = at.checked_add(1) {
            if n < points.len() {
                n
            } else {
                0
            }
        } else {
            0
        };
        let next = points[next_idx];
        let normal = cross(sub(point, first), sub(next, first));
        twice_area[0] += normal.x;
        twice_area[1] += normal.y;
        twice_area[2] += normal.z;
        perimeter += length(sub(next, point));
    }
    let [x, y, z] = twice_area;
    perimeter > 0.0 && (x * x + y * y + z * z).sqrt() < frame.narrow * perimeter
}

/// Whether `ring` closes in the parameter plane of a surface with no
/// periodic parameter and runs clockwise there.
pub(crate) fn clockwise_on_open_carrier(ring: &Ring, frame: &Frame) -> Result<bool, Refusal> {
    if frame.periods.iter().any(Option::is_some) || ring.nodes.len() < 3 {
        return Ok(false);
    }
    Ok(
        matches!(kind_unless_narrow(ring, frame)?, Some(Kind::Closed))
            && signed_area(&uvs(&ring.nodes)) < 0.0,
    )
}

fn to_strip(axis: usize, uv: Uv) -> Uv {
    if axis == 0 {
        uv
    } else {
        [uv[1], -uv[0]]
    }
}

fn from_strip(axis: usize, q: Uv) -> Uv {
    if axis == 0 {
        q
    } else {
        [-q[1], q[0]]
    }
}

pub(crate) fn reversed(nodes: &[Node]) -> Vec<Node> {
    let count = nodes.len();
    (0..count)
        .filter_map(|at| {
            let source = count.checked_sub(1)?.checked_sub(at)?;
            let prev = if let Some(p) = source.checked_sub(1) {
                p
            } else {
                count.checked_sub(1)?
            };
            Some(Node {
                open: nodes[prev].open,
                ..nodes[source]
            })
        })
        .collect()
}

pub(crate) fn regions(rings: Vec<Ring>, frame: &Frame) -> Result<Vec<Region>, Refusal> {
    let mut closed = Vec::new();
    let mut wraps: Vec<(usize, Ring)> = Vec::new();
    let mut flat = false;
    for ring in rings {
        if ring.nodes.len() < 2 {
            continue;
        }
        match kind_unless_narrow(&ring, frame)? {
            Some(Kind::Closed) => closed.push(ring.nodes),
            Some(Kind::Wrap { axis }) => wraps.push((axis, ring)),
            None => flat = true,
        }
    }
    let mut outers = Vec::new();
    let mut holes = Vec::new();
    let cell = match frame.periods {
        [Some(u), Some(v)] => Some(u * v),
        _ => None,
    };
    for mut nodes in closed {
        if nodes.len() < 3 {
            flat = true;
            continue;
        }
        let area = signed_area(&uvs(&nodes));
        let whole = cell.is_some_and(|cell| (area.abs() / 2.0 - cell).abs() <= CELL_RATIO * cell);
        if whole && area < 0.0 {
            nodes = reversed(&nodes);
        }
        if whole || area > 0.0 {
            outers.push(nodes);
        } else {
            holes.push(nodes);
        }
    }
    if let Some((axis, _)) = wraps.first() {
        let axis = *axis;
        if wraps.iter().any(|(other, _)| *other != axis) {
            return Err(Refusal::new(
                "loops wrap around both parameters of the surface",
            ));
        }
        let rings = wraps.into_iter().map(|(_, ring)| ring).collect();
        outers.extend(strips(rings, axis, frame, &holes)?);
    }
    if outers.is_empty() && holes.is_empty() && flat {
        return Ok(Vec::new());
    }
    if outers.is_empty() {
        let Some(domain) = frame.domain else {
            return Err(Refusal::misoriented(
                "the face has no outer loop and its surface no bounded domain",
            ));
        };
        if frame.periods.iter().all(Option::is_none) && reaches_side(domain, &holes) {
            return Err(Refusal::misoriented(
                "a loop running against the face reaches a side of its surface's domain",
            ));
        }
        outers.push(rectangle(domain, frame, &holes));
    }
    assign(outers, holes, frame)
}

fn reaches_side(domain: [[f64; 2]; 2], holes: &[Vec<Node>]) -> bool {
    holes.iter().flatten().any(|node| {
        (0..2).any(|axis| {
            let [low, high] = domain[axis];
            let limit = DOMAIN_CONTACT_RATIO * (high - low);
            node.uv[axis] - low <= limit || high - node.uv[axis] <= limit
        })
    })
}

fn rectangle(domain: [[f64; 2]; 2], frame: &Frame, holes: &[Vec<Node>]) -> Vec<Node> {
    let mut low = [domain[0][0], domain[1][0]];
    for (axis, value) in low.iter_mut().enumerate() {
        if let Some(period) = frame.periods[axis] {
            if let Some(first) = holes.first().and_then(|hole| hole.first()) {
                *value = first.uv[axis] - period / 2.0;
            }
        }
    }
    let high = [
        low[0] + (domain[0][1] - domain[0][0]),
        low[1] + (domain[1][1] - domain[1][0]),
    ];
    [
        [low[0], low[1]],
        [high[0], low[1]],
        [high[0], high[1]],
        [low[0], high[1]],
    ]
    .into_iter()
    .map(|uv| Node {
        uv,
        point: None,
        open: true,
    })
    .collect()
}

struct Outline {
    corners: Vec<Uv>,
    area: f64,
    extent: [[f64; 2]; 2],
}

impl Outline {
    fn new(outer: &[Node]) -> Self {
        let corners = uvs(outer);
        let extent = std::array::from_fn(|axis| {
            corners
                .iter()
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], corner| {
                    [low.min(corner[axis]), high.max(corner[axis])]
                })
        });
        Self {
            area: signed_area(&corners).abs(),
            corners,
            extent,
        }
    }

    fn shift_inside(&self, probe: Uv, periods: [Option<f64>; 2]) -> Result<Option<Uv>, Refusal> {
        let span = [
            cadmpeg_ir::math::Point2::new(self.extent[0][0], self.extent[1][0]),
            cadmpeg_ir::math::Point2::new(self.extent[0][1], self.extent[1][1]),
        ];
        cadmpeg_ir::numeric::planar::find_periodic_lift(
            span,
            cadmpeg_ir::math::Point2::from(probe),
            periods,
            |moved| encloses(self.corners.iter().copied(), moved),
        )
        .map(|found| found.map(|moved| [moved.u - probe[0], moved.v - probe[1]]))
        .map_err(|err| Refusal::resource(format!("periodic lift limit: {err:?}")))
    }
}

fn assign(
    outers: Vec<Vec<Node>>,
    holes: Vec<Vec<Node>>,
    frame: &Frame,
) -> Result<Vec<Region>, Refusal> {
    let mut regions: Vec<Region> = outers
        .into_iter()
        .map(|outer| Region {
            outer,
            holes: Vec::new(),
        })
        .collect();
    if holes.is_empty() {
        return Ok(regions);
    }
    let outlines: Vec<Outline> = regions
        .iter()
        .map(|region| Outline::new(&region.outer))
        .collect();
    let mut holding = Vec::new();
    let mut shifts = vec![[0.0; 2]; outlines.len()];
    for mut hole in holes {
        let Some(probe) = hole.first().map(|node| node.uv) else {
            continue;
        };
        holding.clear();
        for (region, (outline, shift)) in outlines.iter().zip(&mut shifts).enumerate() {
            if let Some(found) = outline.shift_inside(probe, frame.periods)? {
                *shift = found;
                holding.push(region);
            }
        }
        let owner = Nesting::least(holding.iter().copied(), |at| Some(outlines[at].area));
        let Some(region) = owner else {
            return Err(Refusal::misoriented(
                "an inner loop lies outside every outer loop",
            ));
        };
        let [du, dv] = shifts[region];
        for node in &mut hole {
            node.uv = [node.uv[0] + du, node.uv[1] + dv];
        }
        regions[region].holes.push(hole);
    }
    Ok(regions)
}

fn strips(
    rings: Vec<Ring>,
    axis: usize,
    frame: &Frame,
    holes: &[Vec<Node>],
) -> Result<Vec<Vec<Node>>, Refusal> {
    let period = frame.periods[axis]
        .ok_or_else(|| Refusal::new("a loop wraps around a parameter that has no period"))?;
    let mut entries: Vec<(f64, bool, Vec<Node>)> = Vec::new();
    for ring in rings {
        let nodes: Vec<Node> = ring
            .nodes
            .iter()
            .map(|node| Node {
                uv: to_strip(axis, node.uv),
                ..*node
            })
            .collect();
        let rising = to_strip(axis, ring.closure)[0] > 0.0;
        let count = f64::from(
            u32::try_from(nodes.len()).map_err(|_| Refusal::new("a loop has too many samples"))?,
        );
        let mean = nodes.iter().map(|node| node.uv[1]).sum::<f64>() / count;
        entries.push((mean, rising, nodes));
    }
    let other = usize::from(axis == 0);
    if let (Some(cross), [first, second]) = (frame.periods[other], entries.as_mut_slice()) {
        if let RingBand::Above { lower, turns } = ring_band(
            [first.0, second.0],
            [Some(first.1), Some(second.1)],
            cross,
            RING_BAND_RATIO * cross,
        ) {
            let upper = if lower == 0 { second } else { first };
            upper.0 += turns * cross;
            for node in &mut upper.2 {
                node.uv[1] += turns * cross;
            }
        }
    }
    entries.sort_by(|a, b| a.0.total_cmp(&b.0));
    if let Some(cross) = frame.periods[other].filter(|_| entries.iter().any(|entry| entry.1)) {
        let mut moved = 0_usize;
        while moved < entries.len() && entries.first().is_some_and(|entry| !entry.1) {
            let entry = &mut entries[0];
            entry.0 += cross;
            for node in &mut entry.2 {
                node.uv[1] += cross;
            }
            let mean = entry.0;
            let Some(end) = entries[1..]
                .partition_point(|other| !other.0.total_cmp(&mean).is_gt())
                .checked_add(1)
            else {
                return Err(Refusal::new("strip rotation overflow"));
            };
            entries[..end].rotate_left(1);
            moved = moved
                .checked_add(1)
                .ok_or_else(|| Refusal::new("strip rotation overflow"))?;
        }
    }
    let hole_ranges: Vec<[f64; 2]> = holes
        .iter()
        .map(|hole| {
            let xs = hole.iter().map(|node| to_strip(axis, node.uv)[0]);
            let low = xs.clone().fold(f64::INFINITY, f64::min);
            let high = xs.fold(f64::NEG_INFINITY, f64::max);
            [low, high]
        })
        .collect();
    let mut bounds: Vec<(f64, Option<Point3>)> = frame
        .poles
        .iter()
        .map(|(uv, point)| (to_strip(axis, *uv)[1], *point))
        .collect();
    if let (Some(domain), None) = (frame.domain, frame.periods[other]) {
        for end in domain[other] {
            let mut probe = [0.0; 2];
            probe[other] = end;
            bounds.push((to_strip(axis, probe)[1], None));
        }
    }
    let mut out = Vec::new();
    let mut at = 0_usize;
    while at < entries.len() {
        let (mean, rising, ref lower) = entries[at];
        if rising {
            let upper = at
                .checked_add(1)
                .and_then(|next| entries.get(next))
                .filter(|entry| !entry.1)
                .map(|entry| entry.2.clone());
            let upper = match upper {
                Some(upper) => {
                    at = at
                        .checked_add(2)
                        .ok_or_else(|| Refusal::new("strip index overflow"))?;
                    Upper::Ring(upper)
                }
                None => {
                    at = at
                        .checked_add(1)
                        .ok_or_else(|| Refusal::new("strip index overflow"))?;
                    let bound = bounds
                        .iter()
                        .filter(|(value, _)| *value > mean)
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .copied()
                        .ok_or_else(|| {
                            Refusal::new("a wrapping loop bounds a strip with no far side")
                        })?;
                    Upper::Bound(bound)
                }
            };
            out.push(strip(lower.clone(), upper, period, &hole_ranges)?);
        } else {
            at = at
                .checked_add(1)
                .ok_or_else(|| Refusal::new("strip index overflow"))?;
            let bound = bounds
                .iter()
                .filter(|(value, _)| *value < mean)
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .copied()
                .ok_or_else(|| Refusal::new("a wrapping loop bounds a strip with no far side"))?;
            let turned: Vec<Node> = lower
                .iter()
                .map(|node| Node {
                    uv: [-node.uv[0], -node.uv[1]],
                    ..*node
                })
                .collect();
            let ranges: Vec<[f64; 2]> = hole_ranges
                .iter()
                .map(|[low, high]| [-high, -low])
                .collect();
            let polygon = strip(turned, Upper::Bound((-bound.0, bound.1)), period, &ranges)?;
            out.push(
                polygon
                    .into_iter()
                    .map(|node| Node {
                        uv: [-node.uv[0], -node.uv[1]],
                        ..node
                    })
                    .collect(),
            );
        }
    }
    Ok(out
        .into_iter()
        .map(|polygon| {
            polygon
                .into_iter()
                .map(|node| Node {
                    uv: from_strip(axis, node.uv),
                    ..node
                })
                .collect()
        })
        .collect())
}

enum Upper {
    Ring(Vec<Node>),
    Bound((f64, Option<Point3>)),
}

fn crosses(x: f64, period: f64, ranges: &[[f64; 2]]) -> bool {
    ranges.iter().any(|[low, high]| {
        let turns = ((x - low) / period).floor();
        let moved = x - turns * period;
        moved > *low && moved < *high
    })
}

fn strip(
    lower: Vec<Node>,
    upper: Upper,
    period: f64,
    holes: &[[f64; 2]],
) -> Result<Vec<Node>, Refusal> {
    let start = (0..lower.len())
        .find(|at| !crosses(lower[*at].uv[0], period, holes))
        .ok_or_else(|| Refusal::new("every seam of a strip crosses a hole"))?;
    let mut lower = lower;
    lower.rotate_left(start);
    let first_x = lower[0].uv[0];
    let mut unrolled = Vec::new();
    let mut offset = 0.0;
    for (position, node) in lower.iter().enumerate() {
        if position > 0
            && node.uv[0] + offset
                < unrolled.last().map_or(first_x, |last: &Node| last.uv[0]) - period / 2.0
        {
            offset += period;
        }
        unrolled.push(Node {
            uv: [node.uv[0] + offset, node.uv[1]],
            ..*node
        });
    }
    let x0 = first_x;
    let mut end = lower[0];
    end.uv[0] = x0 + period;
    end.open = true;
    unrolled.push(end);
    match upper {
        Upper::Ring(mut ring) => {
            let target = x0 + period;
            let nearest = (0..ring.len())
                .min_by(|a, b| {
                    let gap = |at: usize| {
                        let x = ring[at].uv[0];
                        (x - target - whole_periods(x - target, period)).abs()
                    };
                    gap(*a).total_cmp(&gap(*b))
                })
                .ok_or_else(|| Refusal::new("a wrapping loop has no samples"))?;
            ring.rotate_left(nearest);
            let shift = whole_periods(target - ring[0].uv[0], period);
            let mut offset = shift;
            let mut previous = ring[0].uv[0] + shift;
            for (position, node) in ring.iter().enumerate() {
                let mut x = node.uv[0] + offset;
                if position > 0 && x > previous + period / 2.0 {
                    offset -= period;
                    x -= period;
                }
                previous = x;
                unrolled.push(Node {
                    uv: [x, node.uv[1]],
                    ..*node
                });
            }
            let mut last = ring[0];
            last.uv[0] = ring[0].uv[0] + shift - period;
            last.open = true;
            unrolled.push(last);
        }
        Upper::Bound((at, point)) => {
            let seam_bound = lower[0].uv[1];
            let at = if floats_agree(at, seam_bound) {
                seam_bound
            } else {
                at
            };
            for x in [x0 + period, x0] {
                unrolled.push(Node {
                    uv: [x, at],
                    point,
                    open: true,
                });
            }
        }
    }
    Ok(unrolled)
}

#[cfg(test)]
mod tests;
