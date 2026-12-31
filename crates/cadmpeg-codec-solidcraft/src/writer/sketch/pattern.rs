// SPDX-License-Identifier: Apache-2.0
//! Map a complete indexed grid or turn to the copy relations used on rebuild.

use super::super::expr::{parts_copies, pitch_total, turn_degrees};
use super::{
    indexed_point, point_id, push_named, refuse, scalar, unit_direction, weld, welded, Construct,
    EntityIndices, SketchEntityMap, POINT_AGREEMENT_MM,
};
use crate::history::{pattern_keys, rounded_turn, COUNT_EXTENT, RUN_FIELDS};
use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::shared::{RunSides, Spacing};
use cadmpeg_ir::design::ops::sketch::{
    Operand, Planar, SketchPattern, SketchPatternDirection, SketchPatternLayout,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::scalar::{Angle, Length};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const RADIUS_AGREEMENT_MM: f64 = 1.0e-8;

fn count(ctx: &Construct<'_>, dim: &Dimension<u32>) -> Result<(u32, Option<String>), CodecError> {
    let bad = || refuse("pattern needs an integer count in 1 to 500");
    let (n, expr) = match dim {
        Dimension::Literal(n) => (*n, None),
        Dimension::Parameter(id) => {
            let Some(n) = ctx.source.ir.dimension_value(dim).ok().flatten() else {
                return Err(bad());
            };
            (
                n,
                Some(ctx.lineage.parameters.get(id).ok_or_else(bad)?.clone()),
            )
        }
        Dimension::Negated(_) => return Err(bad()),
    };
    if !(1..=500).contains(&n) {
        return Err(bad());
    }
    Ok((n, expr))
}

fn dimension<T: Copy + serde::de::DeserializeOwned>(
    ctx: &Construct<'_>,
    dim: &Dimension<T>,
    get: fn(T) -> f64,
    unit: &str,
) -> Result<(f64, Option<String>), CodecError> {
    let Some((id, negated)) = dim.binding() else {
        return scalar(ctx.source, ctx.lineage, dim, get, unit);
    };
    let (_, param) = scalar(
        ctx.source,
        ctx.lineage,
        &Dimension::Parameter(id.clone()),
        get,
        unit,
    )?;
    if !negated {
        return Ok((
            get(ctx
                .source
                .ir
                .dimension_value(dim)
                .ok()
                .flatten()
                .ok_or_else(|| refuse("dimension has no cached value"))?),
            param,
        ));
    }
    let value = ctx
        .source
        .ir
        .dimension_value(dim)
        .ok()
        .flatten()
        .ok_or_else(|| refuse("dimension has no cached value"))?;
    Ok((get(value), param.map(|p| format!("-{p}"))))
}

struct Axis {
    vector: [f64; 2],
    line: Option<usize>,
    step: f64,
}

enum Layout {
    Grid(Vec<Axis>),
    Turn { center: usize, step: f64 },
}

#[derive(Default)]
struct Transform {
    center: Option<usize>,
    angle: f64,
    offset: [f64; 2],
    directions: [Option<(usize, [f64; 2])>; 2],
    displacement: [f64; 2],
}

impl Layout {
    fn transform(&self, index: [u32; 2]) -> Transform {
        let mut result = Transform::default();
        match self {
            Self::Turn { center, step } => {
                result.center = Some(*center);
                result.angle = step * f64::from(index[0]);
            }
            Self::Grid(axes) => {
                for (i, axis) in axes.iter().enumerate() {
                    let d = axis.step * f64::from(index[i]);
                    if let Some(line) = axis.line {
                        result.directions[i] = Some((line, [d, 0.0]));
                    }
                    for (k, v) in axis.vector.iter().enumerate() {
                        result.displacement[k] += v * d;
                        if axis.line.is_none() {
                            result.offset[k] += v * d;
                        }
                    }
                }
            }
        }
        result
    }
}

fn layout(
    ctx: &Construct<'_>,
    layout: &SketchPatternLayout<Planar>,
    record: &mut Value,
) -> Result<(Layout, [u32; 2]), CodecError> {
    let mut expressions = json!({});
    let result = match layout {
        SketchPatternLayout::Circular {
            center,
            spacing,
            sides: None | Some(RunSides::One),
        } => {
            let center = ctx
                .map
                .point(center, 0)
                .ok_or_else(|| refuse("missing circular pattern center"))?;
            let (quantity, angle, pitch) = match spacing {
                Spacing::Fit { count: Some(n) } => (n, None, false),
                Spacing::Span {
                    count: Some(n),
                    span: Some(angle),
                } => (n, Some(angle), false),
                Spacing::Pitch {
                    count: Some(n),
                    pitch: Some(angle),
                } => (n, Some(angle), true),
                _ => return Err(refuse("unsupported circular pattern spacing")),
            };
            let (n, binding) = count(ctx, quantity)?;
            if n < 2 {
                return Err(refuse("circular pattern has no copies"));
            }
            let (mut total, mut expression) = match angle {
                Some(a) => dimension(ctx, a, Angle::get, " rad")?,
                None => (std::f64::consts::TAU, None),
            };
            let unspoken =
                || refuse("circular pattern span cannot represent the specified spacing");
            if pitch {
                (total, expression) = pitch_total((n, binding.as_deref()), (total, expression))
                    .ok_or_else(unspoken)?;
            }
            if expression.is_none() {
                total = rounded_turn(total);
            }
            let degrees = turn_degrees(total).ok_or_else(unspoken)?;
            let full = degrees.abs() >= 360.0;
            if let Some(name) = binding {
                record["count_expression"] = json!(name);
            }
            if let Some(expr) = expression {
                expressions[pattern_keys::ANGLE] = json!(expr);
            }
            let mut kind = json!({"type": pattern_keys::CIRCULAR, "center": point_id(center)});
            kind[pattern_keys::ANGLE] = json!(degrees);
            kind[pattern_keys::COUNT] = json!(n);
            record["kind"] = kind;
            (
                Layout::Turn {
                    center,
                    step: total / f64::from(if full { n } else { n - 1 }),
                },
                [n, 1],
            )
        }
        SketchPatternLayout::Linear { directions } if (1..=2).contains(&directions.len()) => {
            let mut axes = Vec::new();
            let mut counts = [1, 1];
            let mut kind = json!({"type": pattern_keys::RECTANGULAR});
            kind[RUN_FIELDS[1].count] = json!(1);
            kind[RUN_FIELDS[1].spacing] = json!(0.0);
            for (i, axis) in directions.iter().enumerate() {
                if !matches!(axis.sides, None | Some(RunSides::One)) {
                    return Err(refuse("unsupported rectangular pattern sides"));
                }
                let suffix = if i == 0 { "" } else { "2" };
                let (vector, line, reversed) = match &axis.direction {
                    Some(SketchPatternDirection::Angle(Dimension::Literal(a))) => {
                        ([a.get().cos(), a.get().sin()], None, false)
                    }
                    Some(SketchPatternDirection::Along { line, reversed }) => {
                        let reversed = reversed.unwrap_or(false);
                        match line {
                            Operand::Frame(PrincipalEntity::XAxis) => ([1.0, 0.0], None, reversed),
                            Operand::Frame(PrincipalEntity::YAxis) => ([0.0, 1.0], None, reversed),
                            _ => {
                                let invalid = || refuse("pattern direction needs a line");
                                let k = ctx.map.curve(line).ok_or_else(invalid)?;
                                let curve = &ctx.curves[k];
                                if curve["type"] != "line" {
                                    return Err(invalid());
                                }
                                let at = |key: &str| {
                                    indexed_point(&curve[key])
                                        .map(|p| ctx.points[p])
                                        .ok_or_else(invalid)
                                };
                                let unit =
                                    unit_direction(at("a")?, at("b")?).ok_or_else(invalid)?;
                                kind[format!("direction{suffix}")] = curve["id"].clone();
                                (unit, Some(k), reversed)
                            }
                        }
                    }
                    _ => return Err(refuse("missing or variable pattern direction")),
                };
                let (quantity, length, span) = match &axis.spacing {
                    Spacing::Pitch {
                        count: Some(n),
                        pitch: Some(d),
                    } => (n, d, false),
                    Spacing::Span {
                        count: Some(n),
                        span: Some(d),
                    } => (n, d, true),
                    _ => return Err(refuse("unsupported rectangular pattern spacing")),
                };
                let (n, binding) = count(ctx, quantity)?;
                counts[i] = n;
                if let Some(name) = binding {
                    expressions[format!("count{suffix}")] = json!(name);
                }
                let (mut step, parameter) = dimension(ctx, length, Length::get, " mm")?;
                if !parts_copies(Some(n), step) || (span && step <= 0.0) {
                    return Err(refuse("invalid pattern distance"));
                }
                if span {
                    let extent = parameter.unwrap_or_else(|| format!("{step} mm"));
                    kind[format!("row{suffix}")] = json!({"distance":COUNT_EXTENT,"extent":extent});
                    step = if n == 1 { 0.0 } else { step / f64::from(n - 1) };
                } else if let Some(name) = parameter {
                    expressions[format!("spacing{suffix}")] = json!(name);
                }
                kind[format!("dir{suffix}")] = json!(vector);
                kind[format!("count{suffix}")] = json!(n);
                kind[format!("spacing{suffix}")] = json!(step);
                if reversed {
                    kind[format!("reversed{suffix}")] = json!(true);
                }
                axes.push(Axis {
                    vector,
                    line,
                    step: if reversed { -step } else { step },
                });
            }
            record["kind"] = kind;
            (Layout::Grid(axes), counts)
        }
        _ => return Err(refuse("unsupported sketch pattern layout")),
    };
    record["expressions"] = expressions;
    Ok(result)
}

fn entity<'a>(
    ctx: &'a Construct<'_>,
    id: &SketchEntityId,
) -> Result<&'a EntityIndices, CodecError> {
    ctx.map
        .0
        .get(id)
        .ok_or_else(|| refuse("missing pattern entity"))
}

pub(super) fn join_copies(
    patterns: &[&SketchPattern<Planar>],
    map: &SketchEntityMap,
    points: &[[f64; 2]],
    welds: &mut BTreeMap<usize, usize>,
) {
    let roles = |id: &SketchEntityId| {
        let entity = map.0.get(id);
        entity.map_or([None; 4], |of| [of.point, of.start, of.end, of.center])
    };
    let join = |welds: &mut BTreeMap<usize, usize>, a: usize, b: usize| {
        let ([x, y], [u, v]) = (points[a], points[b]);
        (x - u).hypot(y - v) <= POINT_AGREEMENT_MM && weld(welds, a, b)
    };
    let mut changed = true;
    while changed {
        changed = false;
        for pattern in patterns {
            for copy in &pattern.instances {
                let (mut copies, mut seeds) = (BTreeMap::new(), BTreeMap::new());
                let entities = pattern.seeds.iter().zip(&copy.entities);
                for (p, q) in entities
                    .flat_map(|(seed, copy)| roles(seed).into_iter().zip(roles(copy)))
                    .filter_map(|(p, q)| p.zip(q))
                {
                    let kept = *copies.entry(welded(welds, p)).or_insert(q);
                    changed |= join(welds, kept, q);
                    let kept = *seeds.entry(welded(welds, q)).or_insert(p);
                    changed |= join(welds, kept, p);
                }
            }
        }
    }
}

pub(super) fn lower(
    ctx: &Construct<'_>,
    pattern: &SketchPattern<Planar>,
    constraints: &mut Vec<Value>,
) -> Result<Value, CodecError> {
    let mut record = json!({"id":format!("pat{}",constraints.len()+1)});
    let (layout, counts) = layout(ctx, &pattern.layout, &mut record)?;
    let size = counts[0] * counts[1];
    if !(2..=500).contains(&size)
        || usize::try_from(size - 1).ok() != Some(pattern.instances.len())
        || pattern.seeds.is_empty()
    {
        return Err(refuse("pattern has missing or excess copies"));
    }
    let mut seeds = Vec::new();
    let mut entities = BTreeSet::new();
    for seed in &pattern.seeds {
        if !entities.insert(seed) {
            return Err(refuse("pattern repeats a seed"));
        }
        let item = entity(ctx, seed)?;
        seeds.push(
            item.curve_id
                .clone()
                .or_else(|| item.point.map(point_id))
                .ok_or_else(|| refuse("invalid pattern seed"))?,
        );
    }
    record["entities"] = json!(seeds);
    let mut instances = Vec::new();
    let mut indices = BTreeSet::new();
    for copy in &pattern.instances {
        let invalid = || refuse("invalid or repeated sketch pattern index");
        let index = match (&layout, copy.index.0.as_slice()) {
            (Layout::Turn { .. }, [i]) => [*i, 0],
            (Layout::Grid(axes), [i]) if axes.len() == 1 => [*i, 0],
            (Layout::Grid(axes), [i, j]) if axes.len() == 2 => [*i, *j],
            _ => return Err(invalid()),
        };
        let index = [
            u32::try_from(index[0]).map_err(|_| invalid())?,
            u32::try_from(index[1]).map_err(|_| invalid())?,
        ];
        if index == [0, 0]
            || index[0] >= counts[0]
            || index[1] >= counts[1]
            || !indices.insert(index)
        {
            return Err(invalid());
        }
        if copy.suppressed == Some(true) || copy.entities.len() != seeds.len() {
            return Err(refuse("suppressed or incomplete pattern instance"));
        }
        let transform = layout.transform(index);
        let mut curves = Vec::new();
        let mut points = BTreeMap::new();
        let mut targets = BTreeSet::new();
        let mut radii = Vec::new();
        let mut bind = |p, q| {
            if p == q
                || Some(q) == transform.center
                || match points.insert(p, q) {
                    Some(prior) => prior != q,
                    None => !targets.insert(q),
                }
            {
                return Err(refuse("pattern does not preserve distinct seed points"));
            }
            Ok(())
        };
        for (original, id) in pattern.seeds.iter().zip(&copy.entities) {
            if !entities.insert(id) {
                return Err(refuse("pattern reuses an entity"));
            }
            let original = entity(ctx, original)?;
            let output = entity(ctx, id)?;
            if let (Some(p), Some(q)) = (original.point, output.point) {
                bind(p, q)?;
                continue;
            }
            let (Some(a), Some(b)) = (original.curve, output.curve) else {
                return Err(refuse("pattern changes the entity type"));
            };
            if matches!(&layout, Layout::Grid(axes) if axes.iter().any(|axis| axis.line == Some(b)))
            {
                return Err(refuse("pattern direction belongs to a copy"));
            }
            let seed = &ctx.curves[a];
            let result = &ctx.curves[b];
            if ["type", "construction", "centerline", "infinite"]
                .iter()
                .any(|&key| seed[key] != result[key])
            {
                return Err(refuse("pattern copy changes a curve"));
            }
            let keys: &[&str] = match seed["type"].as_str() {
                Some("line") => &["a", "b"],
                Some("arc") => &["c", "a", "b"],
                Some("circle") => &["c"],
                Some("ellipse") => &["c", "m"],
                _ => return Err(refuse("unsupported pattern curve")),
            };
            if let Some(radius) = seed["r"].as_f64() {
                if result["r"]
                    .as_f64()
                    .is_none_or(|r| (radius - r).abs() > RADIUS_AGREEMENT_MM)
                {
                    return Err(refuse("pattern radius differs from its seed"));
                }
                radii.push((a, b));
            }
            for &key in keys {
                let p = indexed_point(&seed[key]).ok_or_else(invalid)?;
                let q = indexed_point(&result[key]).ok_or_else(invalid)?;
                bind(p, q)?;
            }
            curves.push(&result["id"]);
        }
        let mut ids = Vec::new();
        let mut pairs = Vec::new();
        let (sin, cos) = transform.angle.sin_cos();
        let [cx, cy] = transform.center.map_or([0.0, 0.0], |i| ctx.points[i]);
        let mut add = |constraint| {
            push_named(constraints, constraint);
            ids.push(format!("k{}", constraints.len()));
        };
        for (p, q) in points {
            let [x, y] = ctx.points[p];
            let [u, v] = ctx.points[q];
            let dx = cx + cos * (x - cx) - sin * (y - cy) + transform.displacement[0] - u;
            let dy = cy + sin * (x - cx) + cos * (y - cy) + transform.displacement[1] - v;
            if dx.hypot(dy) > POINT_AGREEMENT_MM {
                return Err(refuse("pattern point differs from its transformed seed"));
            }
            pairs.push([point_id(p), point_id(q)]);
            add(
                json!({"type":"pattern_point","p":p,"q":q,"center":transform.center,"angle":transform.angle,"offset":transform.offset,"directions":transform.directions}),
            );
        }
        for (a, b) in radii {
            add(json!({"type":"pattern_radius","a":a,"b":b}));
        }
        instances.push(json!({"index":index,"curves":curves,"points":pairs,"constraints":ids}));
    }
    record["instances"] = Value::Array(instances);
    Ok(record)
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::scalar::FiniteReal;

    #[test]
    fn negated_pattern_dimension_negates_cached_number_via_from_cache() {
        use cadmpeg_ir::design::ids::ParameterId;
        use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
        use cadmpeg_ir::ids::ProductDefinitionId;
        let mut ir = cadmpeg_ir::CadIr::empty();
        let pid = ParameterId::mint("test:s:parameter#step").unwrap();
        let scope = ProductDefinitionId::mint("test:s:definition#part").unwrap();
        let mut param = DesignParameter::new(pid.clone(), scope, ParameterDefinition::Driven);
        param.value = Some(ParameterValue::Number(FiniteReal::new(4.0).unwrap()));
        ir.design.parameters.push(param);
        let dim = Dimension::<f64>::Negated(pid);
        assert_eq!(ir.dimension_value(&dim).unwrap(), Some(-4.0));
    }
}
