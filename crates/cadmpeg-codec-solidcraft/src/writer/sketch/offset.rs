// SPDX-License-Identifier: Apache-2.0
//! Match the signed left offset to the stored result before linking the chain.

use super::{
    push_named, refuse, scalar, weld, Construct, Driver, EntityIndices,
    POINT_AGREEMENT_MM as OFFSET_AGREEMENT_MM,
};
use cadmpeg_core::graph::{cycles, dependency_order};
use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::codec::write::ListedExportLoss;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{Planar, SketchOffset};
use cadmpeg_ir::math;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::numeric::planar;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::Length;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

// Millimetres. SolidCraft joins endpoints this close before intersecting carriers.
const JOIN_COINCIDENCE_MM: f64 = 1.0e-6;
// Millimetres. The solver rejects distances and radii at or below this size.
const MIN_OFFSET_MM: f64 = 1.0e-9;
// Square millimetres. The native refresh rejects a collapsed or reversed segment.
const MIN_LINE_PROJECTION_MM2: f64 = 1.0e-9;
const PARALLEL_SINE: f64 = 1.0e-12;
// Relative distance. The solver can change intersection branches inside this band.
const JOIN_TIE: f64 = 1.0e-9;

#[derive(Clone, Copy)]
struct Point2 {
    x: f64,
    y: f64,
}

impl From<Point2> for [f64; 2] {
    fn from(point: Point2) -> Self {
        [point.x, point.y]
    }
}

impl Point2 {
    fn add(self, other: Self) -> Self {
        Self {
            x: self.x + other.x,
            y: self.y + other.y,
        }
    }

    fn sub(self, other: Self) -> Self {
        Self {
            x: self.x - other.x,
            y: self.y - other.y,
        }
    }

    fn scale(self, amount: f64) -> Self {
        Self {
            x: self.x * amount,
            y: self.y * amount,
        }
    }

    fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    fn length(self) -> f64 {
        self.x.hypot(self.y)
    }

    fn distance(self, other: Self) -> f64 {
        self.sub(other).length()
    }

    fn unit(self) -> Option<Self> {
        let length = self.length();
        (length.is_finite() && length > 0.0).then(|| self.scale(1.0 / length))
    }

    fn left(self) -> Self {
        Self {
            x: -self.y,
            y: self.x,
        }
    }
}

impl From<Point2> for math::Point2 {
    fn from(point: Point2) -> Self {
        Self::new(point.x, point.y)
    }
}

impl From<FinitePoint2> for Point2 {
    fn from(point: FinitePoint2) -> Self {
        let math::Point2 { u, v } = point.get();
        Self { x: u, y: v }
    }
}

#[derive(Clone, Copy)]
enum Support {
    Line { start: Point2, end: Point2 },
    Circle { center: Point2, radius: f64 },
}

fn join_centers(
    ctx: &Construct<'_>,
    centers: [Option<usize>; 2],
    welds: &mut BTreeMap<usize, usize>,
) -> Result<Point2, CodecError> {
    let [Some(a), Some(b)] = centers else {
        return Err(refuse("offset needs a center"));
    };
    let [first, second] = [a, b].map(|index| {
        let [x, y] = ctx.points[index];
        Point2 { x, y }
    });
    if first.distance(second) > OFFSET_AGREEMENT_MM {
        return Err(refuse("offset needs concentric curves"));
    }
    weld(welds, a, b);
    Ok(first)
}

struct Piece {
    source: usize,
    output: usize,
    from: Point2,
    to: Point2,
    start: Point2,
    end: Point2,
    endpoints: [usize; 2],
    actual: [Point2; 2],
    support: Support,
}

fn piece(
    ctx: &Construct<'_>,
    source: &EntityIndices,
    output: &EntityIndices,
    distance: f64,
    welds: &mut BTreeMap<usize, usize>,
) -> Result<Piece, CodecError> {
    let missing = || refuse("offset needs a line or arc");
    let point = |index: usize| {
        let [x, y] = ctx.points[index];
        Point2 { x, y }
    };
    let from = point(source.start.ok_or_else(missing)?);
    let to = point(source.end.ok_or_else(missing)?);
    let endpoints = [
        output.start.ok_or_else(missing)?,
        output.end.ok_or_else(missing)?,
    ];
    let actual = endpoints.map(point);
    let [source_center, output_center] = [source.center, output.center];
    let source = source
        .curve
        .ok_or_else(|| refuse("offset needs a source curve"))?;
    let output = output
        .curve
        .ok_or_else(|| refuse("offset needs an output curve"))?;
    let a = &ctx.curves[source];
    let b = &ctx.curves[output];
    if a["type"] != b["type"]
        || from.distance(to) <= OFFSET_AGREEMENT_MM
        || actual[0].distance(actual[1]) <= OFFSET_AGREEMENT_MM
    {
        return Err(refuse("offset has mismatched or collapsed curves"));
    }
    let (start, end, support) = match a["type"].as_str() {
        Some("line") => {
            let vector = to.sub(from);
            let direction = vector.unit().ok_or_else(|| refuse("invalid offset line"))?;
            if actual[1].sub(actual[0]).dot(vector) <= MIN_LINE_PROJECTION_MM2 {
                return Err(refuse("offset line is reversed or collapsed"));
            }
            let normal = direction.left().scale(distance);
            let (start, end) = (from.add(normal), to.add(normal));
            (start, end, Support::Line { start, end })
        }
        Some("arc") => {
            let center = join_centers(ctx, [source_center, output_center], welds)?;
            let r = from.distance(center);
            let radius = r - distance;
            if r <= MIN_OFFSET_MM
                || radius <= MIN_OFFSET_MM
                || (to.distance(center) - r).abs() > OFFSET_AGREEMENT_MM
                || actual
                    .iter()
                    .any(|p| (p.distance(center) - radius).abs() > OFFSET_AGREEMENT_MM)
            {
                return Err(refuse("offset arc radius disagrees with its distance"));
            }
            let project = |p: Point2| center.add(p.sub(center).scale(radius / p.distance(center)));
            (
                project(from),
                project(to),
                Support::Circle { center, radius },
            )
        }
        _ => return Err(refuse("offset needs lines or arcs")),
    };
    Ok(Piece {
        source,
        output,
        from,
        to,
        start,
        end,
        endpoints,
        actual,
        support,
    })
}

fn intersections(first: Support, second: Support) -> Vec<Point2> {
    let found = match (first, second) {
        (Support::Line { start: a, end: b }, Support::Line { start: c, end: d }) => {
            let [a, b, c, d] = [a, b, c, d].map(math::Point2::from);
            [
                planar::line_crossing(a, b, c, d, PARALLEL_SINE).map(Point2::from),
                None,
            ]
        }
        (Support::Line { start, end }, Support::Circle { center, radius })
        | (Support::Circle { center, radius }, Support::Line { start, end }) => {
            let [start, end, center] = [start, end, center].map(math::Point2::from);
            match planar::line_circle_intersections(start, end, center, radius) {
                Some(crossings) => crossings.map(|(_, point)| Some(point.into())),
                None => [
                    planar::line_circle_touch(start, end, center, radius, OFFSET_AGREEMENT_MM)
                        .map(|(_, point)| point.into()),
                    None,
                ],
            }
        }
        (
            Support::Circle {
                center: c0,
                radius: r0,
            },
            Support::Circle {
                center: c1,
                radius: r1,
            },
        ) => {
            if c0.distance(c1) <= OFFSET_AGREEMENT_MM {
                return Vec::new();
            }
            let [c0, c1] = [c0, c1].map(math::Point2::from);
            match planar::circle_intersections(c0, r0, c1, r1) {
                Some(crossings) if crossings != [None; 2] => {
                    crossings.map(|point| point.map(Point2::from))
                }
                _ => [
                    planar::circle_touch(c0, r0, c1, r1, OFFSET_AGREEMENT_MM).map(Point2::from),
                    None,
                ],
            }
        }
    };
    match found {
        [Some(a), Some(b)] if a.distance(b) <= 2.0 * OFFSET_AGREEMENT_MM => {
            vec![a.add(b).scale(0.5)]
        }
        found => found.into_iter().flatten().collect(),
    }
}

fn joint(
    first: &Piece,
    second: &Piece,
    welds: &mut BTreeMap<usize, usize>,
) -> Result<Point2, CodecError> {
    let a = first.endpoints[1];
    let b = second.endpoints[0];
    if first.actual[1].distance(second.actual[0]) > OFFSET_AGREEMENT_MM {
        return Err(refuse("offset output endpoints do not meet"));
    }
    weld(welds, a, b);
    if first.end.distance(second.start) < JOIN_COINCIDENCE_MM {
        return Ok(first.end);
    }
    let guess = first.end.add(second.start).scale(0.5);
    let mut candidates = intersections(first.support, second.support);
    candidates.sort_by(|a, b| a.distance(guess).total_cmp(&b.distance(guess)));
    match candidates.as_slice() {
        [a, b]
            if (b.distance(guess) - a.distance(guess)).abs()
                <= JOIN_TIE * (1.0 + a.distance(*b)) =>
        {
            Err(refuse("offset has an ambiguous joint"))
        }
        [p, ..] => Ok(*p),
        [] => Err(refuse("offset curves do not meet")),
    }
}

fn order(pieces: &[Piece]) -> Result<(Vec<usize>, bool), CodecError> {
    let mut next = Vec::with_capacity(pieces.len());
    let mut incoming = BTreeSet::new();
    let starts =
        PointGrid::<Point2, 2>::of(OFFSET_AGREEMENT_MM, pieces.iter().map(|piece| piece.from));
    for current in pieces {
        let mut successor = None;
        for (i, _) in starts.nearby(current.to) {
            if successor.replace(i).is_some() || !incoming.insert(i) {
                return Err(refuse("offset source chain branches"));
            }
        }
        next.push(successor);
    }
    let start = (0..pieces.len()).find(|i| !incoming.contains(i));
    let first = start.unwrap_or(0);
    let mut order = Vec::with_capacity(pieces.len());
    let mut index = Some(first);
    while let Some(i) = index {
        order.push(i);
        index = next[i];
        if index == Some(first) {
            break;
        }
    }
    if order.len() != pieces.len() || index.is_some() != start.is_none() {
        return Err(refuse("offset sources do not form one directed chain"));
    }
    Ok((order, start.is_none()))
}

// SolidCraft refreshes each offset once, in array order.
pub(super) fn lower_all(
    ctx: &Construct<'_>,
    offsets: &[&SketchOffset<Planar>],
    drivers: &BTreeMap<&SketchEntityId, Driver>,
    welds: &mut BTreeMap<usize, usize>,
    constraints: &mut Vec<Value>,
) -> Result<Vec<Value>, CodecError> {
    let sources = |index: usize| {
        let sources = offsets[index].pairs.iter().map(|[source, _]| source);
        sources.filter_map(|source| match drivers.get(source) {
            Some(Driver::Offset(parent)) => Some(*parent),
            _ => None,
        })
    };
    let mut left_out = BTreeSet::new();
    let order = loop {
        let kept = |index: usize| {
            let left_out = &left_out;
            sources(index)
                .filter(move |parent| !left_out.contains(&index) && !left_out.contains(parent))
        };
        let order = dependency_order(offsets.len(), kept, |index| index);
        if order.len() == offsets.len() {
            break order;
        }
        let sets = cycles(offsets.len(), kept).sets;
        left_out.extend(sets.into_iter().filter_map(|set| set.into_iter().max()));
    };
    let outputs = left_out
        .iter()
        .filter_map(|&index| offsets[index].pairs.first())
        .map(|[_, output]| output.to_string());
    ctx.lineage
        .losses
        .borrow_mut()
        .extend(ListedExportLoss::DependencyCycleBroken.note(
            "SolidCraft",
            "refreshes each sketch offset once, and leaves out one offset of each cycle, the one \
             that gives these curves",
            outputs,
        ));
    order
        .into_iter()
        .filter(|index| !left_out.contains(index))
        .map(|index| lower(ctx, offsets[index], welds, constraints))
        .collect()
}

fn lower(
    ctx: &Construct<'_>,
    offset: &SketchOffset<Planar>,
    welds: &mut BTreeMap<usize, usize>,
    constraints: &mut Vec<Value>,
) -> Result<Value, CodecError> {
    let (value, param, reverse) = match offset.distance.binding() {
        Some((id, true)) => {
            let signed = ctx
                .source
                .ir
                .dimension_value(&offset.distance)
                .ok()
                .flatten()
                .ok_or_else(|| refuse("dimension has no cached value"))?;
            let (_, p) = scalar(
                ctx.source,
                ctx.lineage,
                &Dimension::Parameter(id.clone()),
                Length::get,
                " mm",
            )?;
            (-signed.get(), p, true)
        }
        _ => {
            let (v, p) = scalar(
                ctx.source,
                ctx.lineage,
                &offset.distance,
                Length::get,
                " mm",
            )?;
            if p.is_none() && v < 0.0 {
                (-v, None, true)
            } else {
                (v, p, false)
            }
        }
    };
    let distance = if reverse { -value } else { value };
    if !(1..=10_000).contains(&offset.pairs.len())
        || distance.abs() <= MIN_OFFSET_MM
        || !distance.is_finite()
        || distance.abs() >= 1.0e9
    {
        return Err(refuse("invalid offset distance or pair count"));
    }
    let mut seen = BTreeSet::new();
    let mut pieces = Vec::new();
    let mut sources = Vec::new();
    let mut outputs = Vec::new();
    for [source, output] in &offset.pairs {
        if !seen.insert(source) || !seen.insert(output) {
            return Err(refuse("offset reuses a curve"));
        }
        let src = ctx
            .map
            .0
            .get(source)
            .ok_or_else(|| refuse("missing offset source"))?;
        let dst = ctx
            .map
            .0
            .get(output)
            .ok_or_else(|| refuse("missing offset output"))?;
        if offset.pairs.len() == 1 {
            let a = &ctx.curves[src
                .curve
                .ok_or_else(|| refuse("missing offset source curve"))?];
            let b = &ctx.curves[dst
                .curve
                .ok_or_else(|| refuse("missing offset output curve"))?];
            if a["type"] == "line" {
                return Err(refuse(
                    "has an unsupported constraint relation for a single line offset",
                ));
            }
            if a["type"] == "circle" {
                let r = a["r"]
                    .as_f64()
                    .ok_or_else(|| refuse("missing source radius"))?
                    - distance;
                if b["type"] != "circle"
                    || r <= MIN_OFFSET_MM
                    || b["r"]
                        .as_f64()
                        .is_none_or(|actual| (r - actual).abs() > OFFSET_AGREEMENT_MM)
                {
                    return Err(refuse(
                        "offset circle disagrees with its source or distance",
                    ));
                }
                join_centers(ctx, [src.center, dst.center], welds)?;
                sources.push(json!([a["id"], true]));
                outputs.push(&b["id"]);
                break;
            }
        }
        pieces.push(piece(ctx, src, dst, distance, welds)?);
    }
    let mut closed = true;
    if !pieces.is_empty() {
        let (indices, cycle) = order(&pieces)?;
        closed = cycle;
        let first = &pieces[indices[0]];
        let last = &pieces[indices[indices.len() - 1]];
        let initial = if closed {
            joint(last, first, welds)?
        } else {
            first.start
        };
        let mut start = initial;
        let mut nodes = PointGrid::<Point2, 2>::new(OFFSET_AGREEMENT_MM);
        for (i, index) in indices.iter().enumerate() {
            let current = &pieces[*index];
            let end = if let Some(next) = indices.get(i + 1) {
                joint(current, &pieces[*next], welds)?
            } else if closed {
                initial
            } else {
                current.end
            };
            if !(start.distance(current.actual[0]) <= OFFSET_AGREEMENT_MM
                && end.distance(current.actual[1]) <= OFFSET_AGREEMENT_MM)
                || nodes.first_near(start).is_some()
            {
                return Err(refuse(
                    "offset output branches or disagrees with its signed distance",
                ));
            }
            nodes.push(start);
            start = end;
            sources.push(json!([ctx.curves[current.source]["id"], true]));
            outputs.push(&ctx.curves[current.output]["id"]);
        }
        if !closed && nodes.first_near(start).is_some() {
            return Err(refuse("open offset output rejoins the chain"));
        }
    }
    let mut dimension =
        json!({"type":"offset_distance","output":outputs[0],"value":value,"reverse":reverse});
    if let Some(param) = param {
        dimension["param"] = json!(param);
    }
    push_named(constraints, dimension);
    Ok(json!({"sources":sources,"outputs":outputs,"distance":distance,"closed":closed}))
}

#[cfg(test)]
mod tests {
    use super::{intersections, Point2, Support, OFFSET_AGREEMENT_MM};

    const GAP: f64 = 0.5 * OFFSET_AGREEMENT_MM;

    fn circle(x: f64) -> Support {
        Support::Circle {
            center: Point2 { x, y: 0.0 },
            radius: 5.0,
        }
    }

    fn line(x: f64) -> Support {
        Support::Line {
            start: Point2 { x, y: -1.0 },
            end: Point2 { x, y: 1.0 },
        }
    }

    #[test]
    fn carriers_that_miss_by_less_than_the_agreement_meet_at_one_point() {
        for second in [circle(10.0 + GAP), line(5.0 + GAP)] {
            let points = intersections(circle(0.0), second);
            let [point] = points.as_slice() else {
                panic!("{} points", points.len());
            };
            assert!(point.distance(Point2 { x: 5.0, y: 0.0 }) <= OFFSET_AGREEMENT_MM);
        }
    }

    #[test]
    fn carriers_that_miss_by_more_than_the_agreement_do_not_meet() {
        for second in [circle(10.0 + 4.0 * GAP), line(5.0 + 4.0 * GAP)] {
            assert!(intersections(circle(0.0), second).is_empty());
        }
    }

    #[test]
    fn a_tangent_is_one_point_and_a_secant_two() {
        for (second, count) in [
            (circle(10.0), 1),
            (line(5.0), 1),
            (circle(8.0), 2),
            (line(4.0), 2),
        ] {
            assert_eq!(intersections(circle(0.0), second).len(), count);
        }
    }

    #[test]
    fn negated_offset_distance_negates_cached_length_via_from_cache() {
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::ids::ParameterId;
        use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
        use cadmpeg_ir::ids::ProductDefinitionId;
        use cadmpeg_ir::scalar::FiniteReal;

        let mut ir = cadmpeg_ir::CadIr::empty();
        let pid = ParameterId::mint("test:s:parameter#off").unwrap();
        let scope = ProductDefinitionId::mint("test:s:definition#part").unwrap();
        let mut param = DesignParameter::new(pid.clone(), scope, ParameterDefinition::Driven);
        param.value = Some(ParameterValue::Number(FiniteReal::new(3.5).unwrap()));
        ir.design.parameters.push(param);
        let dim = Dimension::<f64>::Negated(pid);
        assert_eq!(ir.dimension_value(&dim).unwrap(), Some(-3.5));
    }
}
