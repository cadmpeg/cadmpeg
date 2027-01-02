// SPDX-License-Identifier: Apache-2.0
//! The arrays of a `CadmpegSketch` prim (spec §19.4) and their inverse.
//!
//! An entity or a constraint keeps in the record what no array holds, in the
//! `entities` and `constraints` members, by its place in the arrays.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_front;
use cadmpeg_core::json;
use serde_json::{Map, Value};

use super::record::{Data, Held};
use super::table::{at, camel, put, snake, take};

/// The member of the sketch record that holds its entities or constraints.
pub(crate) const ENTITIES: &str = "entities";
pub(crate) const CONSTRAINTS: &str = "constraints";
/// The member of a sketch record in the writer that holds the identity of
/// each entity, in the order of the entities.
pub(crate) const ENTITY_SOURCES: &str = "_entity_sources";
/// The member that holds the identity of each constraint.
pub(crate) const CONSTRAINT_SOURCES: &str = "_constraint_sources";
/// The member of the sketch record that states a spatial sketch.
pub(crate) const SPATIAL: &str = "spatial";
/// The relationship to the parameters of the dimensions.
pub(crate) const PARAMETERS: &str = "cadmpeg:sketch:parameters";

pub(crate) const PREFIX: &str = "cadmpeg:sketch:";
/// The greatest relative difference that the arrays make in a number.
const SAME: f64 = 1e-12;
const FRAME: i64 = -1;
const FRAME_ROLES: &[&str] = &["xAxis", "yAxis", "origin"];
const SOLVE_STATES: &[&str] = &["full", "under", "notFull", "over", "inconsistent"];

/// What the encoder of a sketch asks about identities.
pub(crate) trait Names {
    /// The place in the sketch of the entity with identity `id`.
    fn entity(&self, id: &str) -> Option<i64>;
    /// The value property of parameter `id`.
    fn parameter(&self, id: &str) -> Option<(f64, String)>;
}

/// The properties of a sketch: the type, the name, and the value of each,
/// and the paths of the parameter properties that the dimensions use.
#[derive(Debug, Default)]
pub(crate) struct Packed {
    pub(crate) properties: Vec<(&'static str, String, Data)>,
    pub(crate) parameters: Vec<String>,
}

impl Packed {
    fn texts(&mut self, name: &str, values: Vec<String>) {
        if !values.is_empty() {
            self.push("uniform token[]", name, Data::Texts(values));
        }
    }

    fn integers(&mut self, name: &str, values: Vec<i64>) {
        if !values.is_empty() {
            self.push("uniform int[]", name, Data::Integers(values));
        }
    }

    fn reals(&mut self, name: &str, values: Vec<f64>) {
        if !values.is_empty() {
            self.push("uniform double[]", name, Data::Reals(values));
        }
    }

    fn push(&mut self, ty: &'static str, name: &str, data: Data) {
        self.properties.push((ty, format!("{PREFIX}{name}"), data));
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Shape {
    points: Vec<[f64; 3]>,
    scalars: Vec<f64>,
}

fn length<T>(items: &[T]) -> Option<i64> {
    i64::try_from(items.len()).ok()
}

fn point(value: &Value) -> Option<[f64; 2]> {
    let fields = value.as_object().filter(|fields| fields.len() == 2)?;
    Some([fields.get("u")?.as_f64()?, fields.get("v")?.as_f64()?])
}

fn numbers<const N: usize>(value: &Value) -> Option<[f64; N]> {
    let items = value.as_array()?;
    let numbers: Vec<f64> = items.iter().map(Value::as_f64).collect::<Option<_>>()?;
    numbers.try_into().ok()
}

fn uv([u, v]: [f64; 2]) -> Value {
    json!({ "u": u, "v": v })
}

/// The arrays of a planar curve, where they hold all of it.
fn shape(kind: &str, curve: &Value, units: f64) -> Option<Shape> {
    let field = |name: &str| curve.get(name);
    let real = |name: &str| field(name)?.as_f64();
    let flat = |[u, v]: [f64; 2]| [u / units, v / units, 0.0];
    let shape = match kind {
        "point" => Shape {
            points: vec![flat(point(curve)?)],
            scalars: Vec::new(),
        },
        "line" => Shape {
            points: vec![flat(point(field("start")?)?), flat(point(field("end")?)?)],
            scalars: Vec::new(),
        },
        "infinite_line" => {
            let through = point(field("through")?)?;
            let direction: [f64; 2] = numbers(field("direction")?)?;
            Shape {
                points: vec![flat(through)],
                scalars: direction.to_vec(),
            }
        }
        "circle" => Shape {
            points: vec![flat(point(field("center")?)?)],
            scalars: vec![real("radius")? / units],
        },
        "arc" => Shape {
            points: vec![flat(point(field("center")?)?)],
            scalars: vec![
                real("radius")? / units,
                real("start")?.to_degrees(),
                real("end")?.to_degrees(),
            ],
        },
        "ellipse" => {
            let major: [f64; 2] = numbers(field("major")?)?;
            let radii: [f64; 2] = numbers(field("radii")?)?;
            let mut scalars = major.to_vec();
            scalars.extend(radii.map(|radius| radius / units));
            if let Some(range) = field("range") {
                scalars.extend(numbers::<2>(range)?.map(f64::to_degrees));
            }
            Shape {
                points: vec![flat(point(field("center")?)?)],
                scalars,
            }
        }
        "nurbs" => {
            let poles = field("poles")?;
            let points = poles.get("points")?.as_array()?;
            let weighted = poles.get("kind")?.as_str()? == "rational";
            let knots = field("knots")?.as_array()?;
            let mut held = Vec::new();
            let mut weights = Vec::new();
            for pole in points {
                if weighted {
                    held.push(flat(point(pole.get("point")?)?));
                    weights.push(pole.get("weight")?.as_f64()?);
                } else {
                    held.push(flat(point(pole)?));
                }
            }
            let mut scalars = vec![real("degree")? + 1.0];
            for knot in knots {
                scalars.push(knot.as_f64()?);
            }
            scalars.extend(weights);
            Shape {
                points: held,
                scalars,
            }
        }
        _ => return None,
    };
    let held = curve_of(kind, &shape, units)?;
    same(&held, curve).then_some(shape)
}

/// The curve that the arrays hold: the inverse of [`shape`].
fn curve_of(kind: &str, shape: &Shape, units: f64) -> Option<Value> {
    let flat = |[u, v, _]: [f64; 3]| uv([u * units, v * units]);
    let scalars = shape.scalars.as_slice();
    Some(match (kind, shape.points.as_slice()) {
        ("point", [at]) if scalars.is_empty() => flat(*at),
        ("line", [start, end]) if scalars.is_empty() => {
            json!({ "start": flat(*start), "end": flat(*end) })
        }
        ("infinite_line", [through]) => {
            let [u, v] = scalars else { return None };
            json!({ "through": flat(*through), "direction": [u, v] })
        }
        ("circle", [center]) => {
            let [radius] = scalars else { return None };
            json!({ "center": flat(*center), "radius": radius * units })
        }
        ("arc", [center]) => {
            let [radius, start, end] = scalars else {
                return None;
            };
            json!({
                "center": flat(*center),
                "radius": radius * units,
                "start": start.to_radians(),
                "end": end.to_radians(),
            })
        }
        ("ellipse", [center]) => {
            let ([u, v, first, second], range) = scalars.split_first_chunk()?;
            let mut curve = json!({
                "center": flat(*center),
                "major": [u, v],
                "radii": [first * units, second * units],
            });
            match range {
                [] => {}
                [start, end] => {
                    curve["range"] = json!([start.to_radians(), end.to_radians()]);
                }
                _ => return None,
            }
            curve
        }
        ("nurbs", points) => {
            let (order, rest) = scalars.split_first()?;
            let degree = (0..u16::MAX).find(|degree| f64::from(*degree) + 1.0 == *order)?;
            let knot_len = points
                .len()
                .checked_add(usize::from(degree))?
                .checked_add(1)?;
            let (knots, weights) = rest.split_at_checked(knot_len)?;
            let poles = if weights.is_empty() {
                let points: Vec<Value> = points.iter().map(|at| flat(*at)).collect();
                json!({ "kind": "polynomial", "points": points })
            } else if weights.len() == points.len() {
                let points: Vec<Value> = points
                    .iter()
                    .zip(weights)
                    .map(|(at, weight)| json!({ "point": flat(*at), "weight": weight }))
                    .collect();
                json!({ "kind": "rational", "points": points })
            } else {
                return None;
            };
            json!({
                "degree": degree,
                "knots": knots,
                "periodic": false,
                "poles": poles,
            })
        }
        _ => return None,
    })
}

/// Whether two records differ in no more than the last digits of a number.
pub(crate) fn same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => match (left.as_f64(), right.as_f64()) {
            (Some(left), Some(right)) => {
                (left - right).abs() <= SAME * left.abs().max(right.abs()).max(1.0)
            }
            _ => left == right,
        },
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(a, b)| same(a, b))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .all(|(key, a)| right.get(key).is_some_and(|b| same(a, b)))
        }
        _ => left == right,
    }
}

/// Takes out of `record` each member that every entity and constraint has and
/// that states nothing.
fn drop_defaults(record: &mut Value) {
    for (field, empty) in [
        ("roles", json!([])),
        ("native_options", json!({})),
        ("source_settings", json!({})),
    ] {
        if record.get(field) == Some(&empty) {
            take(record, field);
        }
    }
}

fn restore_defaults(record: &mut Value, entity: bool) {
    let Some(fields) = record.as_object_mut() else {
        return;
    };
    if entity {
        fields.entry("roles").or_insert_with(|| json!([]));
    }
    for field in ["native_options", "source_settings"] {
        fields.entry(field).or_insert_with(|| json!({}));
    }
}

/// The records that the arrays do not hold whole, as a table of their
/// places.
fn rest(records: Vec<Value>) -> Option<Value> {
    let (places, data): (Vec<i64>, Vec<Value>) = (0_i64..)
        .zip(records)
        .filter(|(_, record)| record.as_object().is_some_and(|fields| !fields.is_empty()))
        .unzip();
    (!places.is_empty()).then(|| json!({ "places": places, "data": data }))
}

/// How a relation holds an operand: as an operand or as an entity identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    Operand(&'static str),
    Entity(&'static str),
    Operands(&'static str),
    Entities(&'static str),
}

/// The unit of the value of a dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    None,
    Length,
    Angle,
    Number,
}

/// The operands of a relation in the order of the arrays, and the unit of
/// its value.
const fn relation(kind: &str) -> Option<(&'static [Use], Unit)> {
    use Use::{Entities, Entity, Operand, Operands};
    const PAIR: &[Use] = &[Operand("a"), Operand("b")];
    Some(match kind.as_bytes() {
        b"coincident" | b"concentric" | b"collinear" | b"parallel" | b"perpendicular"
        | b"tangent" | b"curvature" | b"horizontal" | b"vertical" => (PAIR, Unit::None),
        b"midpoint" => (&[Entity("point"), Operand("of")], Unit::None),
        b"symmetric" => (&[Operand("a"), Operand("b"), Operand("about")], Unit::None),
        b"equal" => (&[Operands("members")], Unit::None),
        b"fixed" => (&[Operand("of")], Unit::None),
        b"distance" => (PAIR, Unit::Length),
        b"angle" => (&[Operands("between/value")], Unit::Angle),
        b"radial" => (&[Entity("of")], Unit::Length),
        b"length" => (&[Entities("of")], Unit::Length),
        b"pierce" => (&[Entity("point"), Operand("curve")], Unit::None),
        b"weight" => (&[Entity("pole")], Unit::Number),
        b"fixed_length" | b"fixed_angle" => (&[Entities("of")], Unit::None),
        _ => return None,
    })
}

const RADIAL: [&str; 4] = ["radius", "diameter", "major_radius", "minor_radius"];

impl Unit {
    fn factor(self, units: f64) -> f64 {
        match self {
            Self::Length => units,
            Self::Angle => cadmpeg_ir::design::units::UnitSymbol::Deg.canonical().0,
            Self::None | Self::Number => 1.0,
        }
    }
}

fn operand(value: &Value, names: &dyn Names) -> Option<(i64, String)> {
    let fields = value.as_object().filter(|fields| fields.len() == 2)?;
    let held = fields.get("value")?.as_str()?;
    match fields.get("kind")?.as_str()? {
        "entity" => Some((names.entity(held)?, "self".to_owned())),
        "frame" => {
            let role = camel(held);
            FRAME_ROLES
                .contains(&role.as_str())
                .then_some((FRAME, role))
        }
        _ => None,
    }
}

/// The operands of `relation`, where the arrays hold each.
fn operands(value: &Value, uses: &[Use], names: &dyn Names) -> Option<Vec<(i64, String)>> {
    let entity = |value: &Value| Some((names.entity(value.as_str()?)?, "self".to_owned()));
    let mut out = Vec::new();
    for use_ in uses {
        match *use_ {
            Use::Operand(field) => match at(value, field) {
                Some(held) => out.push(operand(held, names)?),
                None if field == "b" => {}
                None => return None,
            },
            Use::Entity(field) => out.push(entity(at(value, field)?)?),
            Use::Operands(field) => {
                for held in at(value, field)?.as_array()? {
                    out.push(operand(held, names)?);
                }
            }
            Use::Entities(field) => {
                for held in at(value, field)?.as_array()? {
                    out.push(entity(held)?);
                }
            }
        }
    }
    Some(out)
}

struct Dimension {
    value: f64,
    parameter: i64,
    negated: bool,
}

fn dimension(
    value: &Value,
    unit: Unit,
    units: f64,
    names: &dyn Names,
    parameters: &mut Vec<String>,
) -> Option<Dimension> {
    let held = value.get("value")?;
    let kind = value.get("kind")?.as_str()?;
    if kind == "literal" {
        return Some(Dimension {
            value: held.as_f64()? / unit.factor(units),
            parameter: -1,
            negated: false,
        });
    }
    let (number, path) = names.parameter(held.as_str()?)?;
    let negated = kind == "negated";
    let known = (0_i64..)
        .zip(&*parameters)
        .find(|(_, held)| **held == path)
        .map(|(place, _)| place);
    let place = match known {
        Some(place) => place,
        None => {
            let index = length(parameters)?;
            parameters.push(path);
            index
        }
    };
    Some(Dimension {
        value: if negated { -number } else { number },
        parameter: place,
        negated,
    })
}

/// The type token of a relation, and the members that the token states.
fn relation_type(kind: &str, value: &mut Value) -> String {
    match kind {
        "radial" => {
            if let Some(measure) = at(value, "measure").and_then(Value::as_str) {
                if RADIAL.contains(&measure) {
                    let token = camel(measure);
                    take(value, "measure");
                    return token;
                }
            }
        }
        "distance" => {
            for (along, token) in [
                ("horizontal", "horizontalDistance"),
                ("vertical", "verticalDistance"),
            ] {
                if value.get("along") == Some(&json!({ "kind": along })) {
                    take(value, "along");
                    return token.to_owned();
                }
            }
        }
        _ => {}
    }
    camel(kind)
}

fn relation_kind(token: &str) -> (String, Option<(&'static str, Value)>) {
    let kind = snake(token);
    if RADIAL.contains(&kind.as_str()) {
        return ("radial".to_owned(), Some(("measure", Value::from(kind))));
    }
    match token {
        "horizontalDistance" => (
            "distance".to_owned(),
            Some(("along", json!({ "kind": "horizontal" }))),
        ),
        "verticalDistance" => (
            "distance".to_owned(),
            Some(("along", json!({ "kind": "vertical" }))),
        ),
        _ => (kind, None),
    }
}

fn taken(record: &mut Value, field: &str) -> Vec<Value> {
    match take(record, field) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

/// Moves what the arrays hold out of the sketch `record`.
pub(crate) fn pack(record: &mut Value, units: f64, names: &dyn Names) -> Packed {
    let mut out = Packed::default();
    let spatial = take(record, SPATIAL) == Some(Value::Bool(true));
    out.push(
        "uniform token",
        "space",
        Data::Text(if spatial { "spatial" } else { "planar" }.to_owned()),
    );
    if let Some(state) = at(record, "solve/state/kind")
        .and_then(Value::as_str)
        .map(camel)
        .filter(|state| SOLVE_STATES.contains(&state.as_str()))
    {
        take(record, "solve/state");
        out.push("uniform token", "solveState", Data::Text(state));
    }
    drop_defaults(record);
    pack_entities(record, units, names, &mut out);
    pack_loops(record, names, &mut out);
    pack_constraints(record, units, names, &mut out);
    out
}

fn pack_entities(record: &mut Value, units: f64, names: &dyn Names, out: &mut Packed) {
    let mut entities = taken(record, ENTITIES);
    let mut types = Vec::new();
    let mut point_counts = Vec::new();
    let mut points = Vec::new();
    let mut scalar_counts = Vec::new();
    let mut scalars = Vec::new();
    let mut uses = Vec::new();
    let mut centerlines = Vec::new();
    let mut roles: Vec<(i64, i64, String, i64)> = Vec::new();
    for (place, entity) in (0_i64..).zip(&mut entities) {
        drop_defaults(entity);
        let free = at(entity, "definition/kind").and_then(Value::as_str) == Some("free");
        let kind_at = if free {
            "definition/value/kind"
        } else {
            "definition/value/form/kind"
        };
        let kind = at(entity, kind_at)
            .and_then(Value::as_str)
            .unwrap_or("native")
            .to_owned();
        let shape = at(entity, "definition/value/value")
            .filter(|_| free)
            .and_then(|curve| shape(&kind, curve, units));
        types.push(camel(&kind));
        let shape = match shape {
            Some(shape) => {
                take(entity, "definition");
                shape
            }
            None => Shape::default(),
        };
        let Some(point_count) = length(&shape.points) else {
            return;
        };
        let Some(scalar_count) = length(&shape.scalars) else {
            return;
        };
        point_counts.push(point_count);
        points.extend(shape.points.into_iter().flatten());
        scalar_counts.push(scalar_count);
        scalars.extend(shape.scalars);
        uses.push(
            match take(entity, "construction") {
                Some(Value::Bool(true)) => "construction",
                Some(Value::Bool(false)) => "model",
                _ => "unstated",
            }
            .to_owned(),
        );
        if entity.get("centerline") == Some(&Value::Bool(true)) {
            take(entity, "centerline");
            centerlines.push(place);
        }
        let held: Option<Vec<_>> = entity
            .get("roles")
            .and_then(Value::as_array)
            .map(|held| {
                held.iter()
                    .map(|role| {
                        let of = names.entity(role.get("of")?.as_str()?)?;
                        let kind = at(role, "role/kind")?.as_str()?;
                        let index = match at(role, "role/value") {
                            None => -1,
                            Some(value) => value.as_i64()?,
                        };
                        Some((place, of, camel(kind), index))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(held) = held {
            take(entity, "roles");
            roles.extend(held);
        }
    }
    let Some(entity_count) = length(&entities) else {
        return;
    };
    out.integers("entityIds", (0..entity_count).collect());
    out.texts("entityTypes", types);
    out.integers("entityPointCounts", point_counts);
    if !points.is_empty() {
        out.push(
            "uniform point3d[]",
            "entityPoints",
            Data::Vectors(3, points),
        );
    }
    out.integers("entityScalarCounts", scalar_counts);
    out.reals("entityScalars", scalars);
    if uses.iter().any(|use_| use_ != "unstated") {
        out.texts("entityUses", uses);
    }
    out.integers("centerlineEntities", centerlines);
    out.integers("roleEntities", roles.iter().map(|role| role.0).collect());
    out.integers("roleOwners", roles.iter().map(|role| role.1).collect());
    out.integers("roleIndices", roles.iter().map(|role| role.3).collect());
    out.texts("roleTypes", roles.into_iter().map(|role| role.2).collect());
    if let Some(rest) = rest(entities) {
        put(record, ENTITIES, rest);
    }
}

fn pack_loops(record: &mut Value, names: &dyn Names, out: &mut Packed) {
    let Some(loops) = record.get("loops").and_then(Value::as_array) else {
        return;
    };
    let mut counts = Vec::new();
    let mut entities = Vec::new();
    let mut reversed = Vec::new();
    for held in loops {
        let uses = (at(held, "kind").and_then(Value::as_str) == Some("boundary"))
            .then(|| at(held, "value")?.as_array())
            .flatten();
        let Some(uses) = uses else { return };
        let Some(use_count) = length(uses) else {
            return;
        };
        counts.push(use_count);
        for use_ in uses {
            let entity = use_
                .as_object()
                .filter(|fields| fields.len() == 2)
                .and_then(|fields| names.entity(fields.get("entity")?.as_str()?));
            let (Some(entity), Some(flag)) =
                (entity, use_.get("reversed").and_then(Value::as_bool))
            else {
                return;
            };
            entities.push(entity);
            reversed.push(flag);
        }
    }
    take(record, "loops");
    out.integers("loopCounts", counts);
    out.integers("loopEntities", entities);
    if !reversed.is_empty() {
        out.push("uniform bool[]", "loopReversed", Data::Bools(reversed));
    }
}

fn pack_constraints(record: &mut Value, units: f64, names: &dyn Names, out: &mut Packed) {
    let mut constraints = taken(record, CONSTRAINTS);
    let mut types = Vec::new();
    let mut counts = Vec::new();
    let mut used: Vec<(i64, String)> = Vec::new();
    let mut values = Vec::new();
    let mut indices = Vec::new();
    let mut negated = Vec::new();
    for (place, constraint) in (0_i64..).zip(&mut constraints) {
        drop_defaults(constraint);
        let kind = at(constraint, "relation/kind")
            .and_then(Value::as_str)
            .unwrap_or("native")
            .to_owned();
        let mut value = take(constraint, "relation/value").unwrap_or(Value::Null);
        let held = relation(&kind).and_then(|(uses, unit)| {
            if kind == "angle" && at(&value, "between/kind")?.as_str()? != "between" {
                return None;
            }
            Some((operands(&value, uses, names)?, uses, unit))
        });
        let mut dimension = None;
        let mut operand_count = 0;
        let mut token = camel(&kind);
        if let Some((operands, uses, unit)) = held {
            for use_ in uses {
                let (Use::Operand(field)
                | Use::Entity(field)
                | Use::Operands(field)
                | Use::Entities(field)) = *use_;
                let field = field.split('/').next().unwrap_or(field);
                take(&mut value, field);
            }
            if let Some(found) = value
                .get("value")
                .filter(|_| unit != Unit::None)
                .and_then(|held| self::dimension(held, unit, units, names, &mut out.parameters))
            {
                take(&mut value, "value");
                dimension = Some(found);
            }
            token = relation_type(&kind, &mut value);
            let Some(count) = length(&operands) else {
                return;
            };
            operand_count = count;
            used.extend(operands);
            take(constraint, "relation");
            if value.as_object().is_some_and(|fields| !fields.is_empty()) {
                put(constraint, "relation", value);
            }
        } else {
            put(constraint, "relation/value", value);
        }
        types.push(token);
        counts.push(operand_count);
        let dimension = dimension.unwrap_or(Dimension {
            value: f64::NAN,
            parameter: -1,
            negated: false,
        });
        values.push(dimension.value);
        indices.push(dimension.parameter);
        if dimension.negated {
            negated.push(place);
        }
    }
    let Some(constraint_count) = length(&constraints) else {
        return;
    };
    out.integers("constraintIds", (0..constraint_count).collect());
    out.texts("constraintTypes", types);
    out.integers("constraintOperandCounts", counts);
    out.integers(
        "operandEntities",
        used.iter().map(|operand| operand.0).collect(),
    );
    if used.iter().any(|operand| operand.1 != "self") {
        out.texts(
            "operandRoles",
            used.into_iter().map(|operand| operand.1).collect(),
        );
    }
    if values.iter().any(|value| !value.is_nan()) {
        out.reals("constraintValues", values);
    }
    if indices.iter().any(|index| *index >= 0) {
        out.integers("constraintParameters", indices);
    }
    out.integers("negatedConstraints", negated);
    if let Some(rest) = rest(constraints) {
        put(record, CONSTRAINTS, rest);
    }
}

/// What the decoder of a sketch asks about identities.
pub(crate) trait Identities {
    fn entity(&self, place: usize) -> String;
    /// The identity of the parameter at `place` in the relationship.
    fn parameter(&self, place: usize) -> Option<String>;
}

struct Arrays<'h>(&'h Held);

impl Arrays<'_> {
    fn integers(&self, name: &str) -> &[i64] {
        let held = self.0.take(&format!("{PREFIX}{name}"), |data| match data {
            Data::Integers(values) => Some(values.as_slice()),
            _ => None,
        });
        held.unwrap_or_default()
    }

    fn texts(&self, name: &str) -> &[String] {
        let held = self.0.take(&format!("{PREFIX}{name}"), |data| match data {
            Data::Texts(values) => Some(values.as_slice()),
            _ => None,
        });
        held.unwrap_or_default()
    }

    fn reals(&self, name: &str) -> &[f64] {
        let held = self.0.take(&format!("{PREFIX}{name}"), |data| match data {
            Data::Reals(values) | Data::Vectors(3, values) => Some(values.as_slice()),
            _ => None,
        });
        held.unwrap_or_default()
    }

    fn bools(&self, name: &str) -> &[bool] {
        let held = self.0.take(&format!("{PREFIX}{name}"), |data| match data {
            Data::Bools(values) => Some(values.as_slice()),
            _ => None,
        });
        held.unwrap_or_default()
    }

    fn text(&self, name: &str) -> Option<&str> {
        self.0.text(&format!("{PREFIX}{name}"))
    }
}

/// The items of `items` that `counts` gives each record.
fn runs<'v, T>(items: &'v [T], counts: &[i64], name: &str) -> Result<Vec<&'v [T]>, String> {
    let mut rest = items;
    let runs = counts
        .iter()
        .map(|count| {
            usize::try_from(*count)
                .ok()
                .and_then(|count| take_front(&mut rest, count))
                .ok_or_else(|| format!("{PREFIX}{name} does not match its counts"))
        })
        .collect::<Result<_, String>>()?;
    if rest.is_empty() {
        Ok(runs)
    } else {
        Err(format!("{PREFIX}{name} does not match its counts"))
    }
}

/// The records of the places of `ids`, each with the rest that the sketch record
/// keeps in `field`.
fn kept(record: &mut Value, field: &str, ids: &[i64]) -> Result<Vec<Value>, String> {
    let mut out: Vec<Value> = ids.iter().map(|_| Value::Object(Map::new())).collect();
    let Some(mut table) = take(record, field) else {
        return Ok(out);
    };
    let data = taken(&mut table, "data");
    let places = taken(&mut table, "places");
    if data.len() != places.len() {
        return Err(format!("the {field} table has columns of two lengths"));
    }
    for (place, data) in places.iter().zip(data) {
        let slot = place
            .as_u64()
            .and_then(|place| usize::try_from(place).ok())
            .and_then(|place| out.get_mut(place))
            .ok_or_else(|| format!("the {field} table names no place of the arrays"))?;
        *slot = data;
    }
    Ok(out)
}

fn place(ids: &[i64], id: i64) -> Result<usize, String> {
    usize::try_from(id)
        .ok()
        .filter(|place| ids.get(*place) == Some(&id))
        .or_else(|| ids.iter().position(|held| *held == id))
        .ok_or_else(|| format!("no entity has the identity {id}"))
}

/// Puts what the arrays of `held` state back into the sketch `record`, and
/// tells whether the sketch is spatial.
pub(crate) fn unpack(
    record: &mut Value,
    held: &Held,
    units: f64,
    identities: &dyn Identities,
) -> Result<bool, String> {
    let arrays = Arrays(held);
    let spatial = arrays.text("space") == Some("spatial");
    if let Some(state) = arrays.text("solveState") {
        put(record, "solve/state/kind", Value::from(snake(state)));
        if at(record, "solve/status").is_none() {
            put(record, "solve/status", Value::from("current"));
        }
    }
    unpack_entities(record, &arrays, units, identities)?;
    if !spatial && record.get("loops").is_none() {
        let loops = unpack_loops(&arrays, identities)?;
        put(record, "loops", loops);
    }
    unpack_constraints(record, &arrays, units, identities)?;
    restore_defaults(record, false);
    Ok(spatial)
}

fn unpack_entities(
    record: &mut Value,
    arrays: &Arrays<'_>,
    units: f64,
    identities: &dyn Identities,
) -> Result<(), String> {
    let ids = arrays.integers("entityIds");
    let types = arrays.texts("entityTypes");
    if types.len() != ids.len() {
        return Err(format!("{PREFIX}entityTypes does not match entityIds"));
    }
    let points = runs(
        arrays.reals("entityPoints").as_chunks().0,
        arrays.integers("entityPointCounts"),
        "entityPoints",
    )?;
    let scalars = runs(
        arrays.reals("entityScalars"),
        arrays.integers("entityScalarCounts"),
        "entityScalars",
    )?;
    let uses = arrays.texts("entityUses");
    let mut entities = kept(record, ENTITIES, ids)?;
    for (index, (entity, token)) in entities.iter_mut().zip(types).enumerate() {
        if entity.get("definition").is_none() {
            let shape = Shape {
                points: points
                    .get(index)
                    .map(|points| points.to_vec())
                    .unwrap_or_default(),
                scalars: scalars
                    .get(index)
                    .map(|scalars| scalars.to_vec())
                    .unwrap_or_default(),
            };
            let kind = snake(token);
            let curve = curve_of(&kind, &shape, units)
                .ok_or_else(|| format!("entity {index} has not the arrays of its type {token}"))?;
            put(
                entity,
                "definition",
                json!({ "kind": "free", "value": { "kind": kind, "value": curve } }),
            );
        }
        match uses.get(index).map(String::as_str) {
            Some("construction") => {
                put(entity, "construction", Value::Bool(true));
            }
            Some("model") => {
                put(entity, "construction", Value::Bool(false));
            }
            _ => {}
        }
        restore_defaults(entity, true);
    }
    for id in arrays.integers("centerlineEntities") {
        put(
            &mut entities[place(ids, *id)?],
            "centerline",
            Value::Bool(true),
        );
    }
    let owners = arrays.integers("roleOwners");
    let kinds = arrays.texts("roleTypes");
    let indices = arrays.integers("roleIndices");
    for (at, id) in arrays.integers("roleEntities").iter().enumerate() {
        let (Some(owner), Some(kind)) = (owners.get(at), kinds.get(at)) else {
            return Err(format!(
                "{PREFIX}roleEntities has more values than its owners"
            ));
        };
        let mut role = json!({ "kind": snake(kind) });
        if let Some(index) = indices.get(at).filter(|index| **index >= 0) {
            role["value"] = Value::from(*index);
        }
        let owner = identities.entity(place(ids, *owner)?);
        if let Some(Value::Array(roles)) = entities[place(ids, *id)?].get_mut("roles") {
            roles.push(json!({ "of": owner, "role": role }));
        }
    }
    put(record, ENTITIES, Value::Array(entities));
    Ok(())
}

fn unpack_loops(arrays: &Arrays<'_>, identities: &dyn Identities) -> Result<Value, String> {
    let ids = arrays.integers("entityIds");
    let entities = arrays.integers("loopEntities");
    let reversed = arrays.bools("loopReversed");
    if reversed.len() != entities.len() {
        return Err(format!("{PREFIX}loopReversed does not match loopEntities"));
    }
    let uses = entities
        .iter()
        .zip(reversed)
        .map(|(id, reversed)| {
            let entity = identities.entity(place(ids, *id)?);
            Ok(json!({ "entity": entity, "reversed": reversed }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(runs(&uses, arrays.integers("loopCounts"), "loopEntities")?
        .into_iter()
        .map(|uses| json!({ "kind": "boundary", "value": uses }))
        .collect())
}

fn unpack_constraints(
    record: &mut Value,
    arrays: &Arrays<'_>,
    units: f64,
    identities: &dyn Identities,
) -> Result<(), String> {
    let entity_ids = arrays.integers("entityIds");
    let ids = arrays.integers("constraintIds");
    let types = arrays.texts("constraintTypes");
    if types.len() != ids.len() {
        return Err(format!(
            "{PREFIX}constraintTypes does not match constraintIds"
        ));
    }
    let roles = arrays.texts("operandRoles");
    let used: Vec<(i64, &str)> = arrays
        .integers("operandEntities")
        .iter()
        .enumerate()
        .map(|(at, entity)| (*entity, roles.get(at).map_or("self", String::as_str)))
        .collect();
    let used = runs(
        &used,
        arrays.integers("constraintOperandCounts"),
        "operandEntities",
    )?;
    let values = arrays.reals("constraintValues");
    let parameters = arrays.integers("constraintParameters");
    let negated = arrays.integers("negatedConstraints");
    let mut constraints = kept(record, CONSTRAINTS, ids)?;
    for (index, (constraint, token)) in constraints.iter_mut().zip(types).enumerate() {
        restore_defaults(constraint, false);
        if at(constraint, "relation/kind").is_some() {
            continue;
        }
        let (kind, stated) = relation_kind(token);
        let (uses, unit) = relation(&kind)
            .ok_or_else(|| format!("constraint {index} of type {token} has no operands"))?;
        let mut value = take(constraint, "relation").unwrap_or_else(|| json!({}));
        if let Some((field, stated)) = stated {
            put(&mut value, field, stated);
        }
        let entity = |id: i64| Ok::<_, String>(identities.entity(place(entity_ids, id)?));
        let operand = |(id, role): (i64, &str)| {
            Ok::<_, String>(if id == FRAME {
                json!({ "kind": "frame", "value": snake(role) })
            } else {
                json!({ "kind": "entity", "value": entity(id)? })
            })
        };
        let missing = || format!("constraint {index} of type {token} has too few operands");
        let mut rest = used.get(index).copied().unwrap_or_default().iter().copied();
        for use_ in uses {
            match *use_ {
                Use::Operand(field) => match rest.next() {
                    Some(held) => {
                        put(&mut value, field, operand(held)?);
                    }
                    None if matches!(kind.as_str(), "horizontal" | "vertical") && field == "b" => {}
                    None => return Err(missing()),
                },
                Use::Entity(field) => {
                    let held = rest.next().ok_or_else(missing)?;
                    put(&mut value, field, Value::from(entity(held.0)?));
                }
                Use::Operands(field) => {
                    let held = rest.by_ref().map(operand).collect::<Result<Vec<_>, _>>()?;
                    put(&mut value, field, Value::Array(held));
                }
                Use::Entities(field) => {
                    let held = rest
                        .by_ref()
                        .map(|(id, _)| entity(id).map(Value::from))
                        .collect::<Result<Vec<_>, _>>()?;
                    put(&mut value, field, Value::Array(held));
                }
            }
        }
        if kind == "angle" {
            put(&mut value, "between/kind", Value::from("between"));
        }
        if unit != Unit::None && value.get("value").is_none() {
            let parameter = parameters
                .get(index)
                .and_then(|place| usize::try_from(*place).ok());
            let dimension = match parameter {
                Some(place) => {
                    let id = identities.parameter(place).ok_or_else(|| {
                        format!("constraint {index} names no prim of {PARAMETERS}")
                    })?;
                    let kind = if ids.get(index).is_some_and(|id| negated.contains(id)) {
                        "negated"
                    } else {
                        "parameter"
                    };
                    json!({ "kind": kind, "value": id })
                }
                None => {
                    let number = values
                        .get(index)
                        .filter(|value| value.is_finite())
                        .ok_or_else(|| format!("constraint {index} has no value"))?;
                    json!({ "kind": "literal", "value": number * unit.factor(units) })
                }
            };
            put(&mut value, "value", dimension);
        }
        put(
            constraint,
            "relation",
            json!({ "kind": kind, "value": value }),
        );
    }
    put(record, CONSTRAINTS, Value::Array(constraints));
    Ok(())
}

#[cfg(test)]
mod tests;
