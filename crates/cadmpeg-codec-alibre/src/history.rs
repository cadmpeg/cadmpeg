// SPDX-License-Identifier: Apache-2.0
//! The Alibre feature history of the `STEP_DATA` stream.
//!
//! The history lists one feature for each `DESIGNSTATE` of the part state
//! context, in state order. Lengths are millimetres and angles are radians,
//! converted from the centimetre model unit of the stream.

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::math::array::cross;
use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::report::loss::LossNote;

use crate::constraint_check::Geometry;
use crate::dimension_check::{self, DimensionAnnotation};
use crate::frame::{Frame, Vec2, Vec3};
use crate::loss::AlibreLossCode;
use crate::part21::{Instance, Part21, Value};
use crate::sketch::{
    Constraint, Curve, PointRole, Primitive, Sketch, SketchAxis, SketchPoint, Support,
};
use crate::units::{display_units, DisplayUnits, ParameterKind, CM_TO_MM};

const ARC_TOLERANCE: f64 = 1.0e-6;
const SKETCH_DISTANCE_TOLERANCE_MM: f64 = 1.0e-6;

fn bad(what: &str) -> CodecError {
    CodecError::malformed(format_args!("STEP_DATA feature model: {what}"))
}

const LENGTH_CODE: i64 = 0;

const UNITLESS_CODE: i64 = 3;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Parameter {
    pub(crate) record: u32,
    pub(crate) name: String,
    pub(crate) guid: Option<String>,
    pub(crate) kind: ParameterKind,
    pub(crate) equation: Option<String>,
    pub(crate) value: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketch {
    pub(crate) record: u32,
    pub(crate) name: String,
    pub(crate) entities: Vec<(u32, SpatialCurve)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SpatialCurve {
    Point(Vec3),
    Line { start: Vec3, end: Vec3 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum End {
    Blind(usize),
    ThroughAll,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Operation {
    Origin(Vec3),
    Axis {
        origin: Vec3,
        direction: Vec3,
    },
    Plane {
        frame: Frame,
    },
    OffsetPlane {
        base: usize,
        offset: usize,
        frame: Frame,
    },
    Sketch(Box<Sketch>),
    SpatialSketch(Box<SpatialSketch>),
    Extrude {
        cut: Option<bool>,
        sketch: usize,
        end: End,
        reversed: bool,
    },
    Revolve {
        sketch: usize,
        axis_origin: Vec3,
        axis_direction: Vec3,
        axis_feature: Option<usize>,
        angle: usize,
    },
    Fillet {
        radius: usize,
        end_radius: Option<usize>,
        edge_signatures: Vec<String>,
    },
    Chamfer {
        first: usize,
        second: Option<usize>,
        angle: Option<usize>,
        edge_signatures: Vec<String>,
        attributes: Vec<Value>,
    },
    Hole {
        sketch: usize,
        diameter: usize,
        head: Option<(usize, usize)>,
        end: End,
    },
    Loft {
        sections: Vec<usize>,
        attributes: Vec<Value>,
    },
    Sweep {
        profile: usize,
        path: Vec<usize>,
        attributes: Vec<Value>,
        condition: Option<String>,
    },
    Unmapped(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Feature {
    pub(crate) record: u32,
    pub(crate) name: String,
    pub(crate) operation: Operation,
}

#[derive(Debug, Default)]
pub(crate) struct History {
    pub(crate) display_units: DisplayUnits,
    pub(crate) parameters: Vec<Parameter>,
    pub(crate) dimension_annotations: BTreeMap<u32, DimensionAnnotation>,
    pub(crate) features: Vec<Feature>,
    pub(crate) solid_outputs: std::collections::BTreeSet<u32>,
    pub(crate) indexed: BTreeMap<u32, usize>,
    pub(crate) first_unread: Option<usize>,
    pub(crate) document_subtype: Option<i64>,
    pub(crate) losses: Vec<LossNote>,
}

impl History {
    pub(crate) fn document_kind(&self) -> Option<ProductDefinitionKind> {
        match self.document_subtype? {
            1 | 4 => Some(ProductDefinitionKind::Part),
            2 => Some(ProductDefinitionKind::Assembly),
            _ => None,
        }
    }
}

pub(crate) fn document_subtype(part: &Part21) -> Option<i64> {
    let mut found = part
        .instances
        .values()
        .filter(|instance| instance.name == "PROFILE")
        .filter_map(|profile| profile.arg(0).and_then(Value::refs))
        .flatten()
        .filter_map(|id| part.of(id, "INTEGERVALUEPAIR"))
        .filter(|pair| pair.arg(0).and_then(Value::as_str) == Some("subType"))
        .filter_map(|pair| pair.arg(1).and_then(Value::as_int));
    let first = found.next()?;
    found.all(|other| other == first).then_some(first)
}

fn solid_output_shape(operation: &Instance, part: &Part21) -> bool {
    let (arity, settings): (usize, Vec<(usize, Value)>) = match operation.name.as_str() {
        "EXTRUDESKETCHOPERATION" => {
            if !matches!(operation.arg(1), Some(Value::Int(0 | 1))) {
                return false;
            }
            (
                10,
                vec![
                    (4, Value::Null),
                    (5, Value::Null),
                    (6, Value::Null),
                    (7, Value::Int(2)),
                    (8, Value::Null),
                    (9, Value::Enum("F".into())),
                ],
            )
        }
        "REVOLVESKETCHOPERATION" => (
            10,
            vec![
                (1, Value::Int(0)),
                (4, Value::Null),
                (5, Value::Null),
                (6, Value::Int(2)),
                (9, Value::Enum("F".into())),
            ],
        ),
        "SWEEPSKETCHOPERATION" => {
            let condition = operation
                .arg(9)
                .and_then(Value::as_ref)
                .and_then(|id| part.get(id));
            if !condition.is_some_and(|record| {
                record.name == "SWEEPENTIREPATHCONDITION"
                    && record.args.is_empty()
                    && record.parts.is_empty()
            }) {
                return false;
            }
            (
                11,
                vec![
                    (0, Value::List(Vec::new())),
                    (1, Value::Int(0)),
                    (4, Value::Null),
                    (5, Value::Null),
                    (6, Value::Null),
                    (7, Value::Enum("F".into())),
                    (8, Value::Int(2)),
                    (10, Value::Enum("F".into())),
                ],
            )
        }
        _ => return false,
    };
    operation.args.len() == arity
        && settings
            .iter()
            .all(|(index, value)| operation.arg(*index) == Some(value))
}

struct Reader<'a> {
    part: &'a Part21,
    parameter_at: BTreeMap<u32, usize>,
    sketch_at: BTreeMap<u32, usize>,
    plane_at: BTreeMap<u32, usize>,
    axis_at: BTreeMap<u32, usize>,
    history: History,
}

fn point(part: &Part21, id: u32, dims: usize) -> Result<Vec<f64>, CodecError> {
    let record = part
        .of(id, "CARTESIAN_POINT")
        .ok_or_else(|| bad("a point reference does not name a CARTESIAN_POINT"))?;
    reals(record.arg(1), dims)
}

fn reals(value: Option<&Value>, dims: usize) -> Result<Vec<f64>, CodecError> {
    let list = value
        .and_then(Value::as_list)
        .ok_or_else(|| bad("a coordinate list is missing"))?;
    let out: Option<Vec<f64>> = list.iter().map(Value::as_real).collect();
    let out = out.ok_or_else(|| bad("a coordinate is not a number"))?;
    if out.len() == dims {
        Ok(out)
    } else {
        Err(bad("a coordinate list has the wrong length"))
    }
}

fn mm2(values: &[f64]) -> Vec2 {
    [values[0] * CM_TO_MM, values[1] * CM_TO_MM]
}

fn mm3(values: &[f64]) -> Vec3 {
    [
        values[0] * CM_TO_MM,
        values[1] * CM_TO_MM,
        values[2] * CM_TO_MM,
    ]
}

fn direction3(part: &Part21, id: u32) -> Result<Vec3, CodecError> {
    let record = part
        .of(id, "DIRECTION")
        .ok_or_else(|| bad("a direction reference does not name a DIRECTION"))?;
    let v = reals(record.arg(1), 3)?;
    Ok([v[0], v[1], v[2]])
}

fn direction2(part: &Part21, id: u32) -> Result<Vec2, CodecError> {
    let record = part
        .of(id, "DIRECTION")
        .ok_or_else(|| bad("a direction reference does not name a DIRECTION"))?;
    let v = reals(record.arg(1), 2)?;
    Ok([v[0], v[1]])
}

fn reference(record: &Instance, index: usize, what: &str) -> Result<u32, CodecError> {
    record
        .arg(index)
        .and_then(Value::as_ref)
        .ok_or_else(|| bad(what))
}

fn frame(part: &Part21, plane: u32) -> Result<Frame, CodecError> {
    let plane = part
        .of(plane, "PLANE")
        .ok_or_else(|| bad("a plane reference does not name a PLANE"))?;
    let placement = part
        .of(
            reference(plane, 1, "a PLANE has no placement")?,
            "AXIS2_PLACEMENT_3D",
        )
        .ok_or_else(|| bad("a PLANE placement is not an AXIS2_PLACEMENT_3D"))?;
    let origin = mm3(&point(
        part,
        reference(placement, 1, "a placement has no location")?,
        3,
    )?);
    let z = direction3(part, reference(placement, 2, "a placement has no axis")?)?;
    let x = direction3(
        part,
        reference(placement, 3, "a placement has no reference direction")?,
    )?;
    Ok(Frame {
        origin,
        x,
        y: cross(z, x),
        z,
    })
}

pub(crate) fn read_parameter(
    part: &Part21,
    record: u32,
    losses: &mut Vec<LossNote>,
) -> Result<Parameter, CodecError> {
    let instance = part
        .get(record)
        .ok_or_else(|| bad("a parameter reference names no record"))?;
    let name = instance
        .arg(0)
        .and_then(Value::as_str)
        .ok_or_else(|| bad("a parameter has no name"))?
        .to_owned();
    let guid = instance.arg(2).and_then(Value::as_str).map(str::to_owned);
    let equation = instance
        .arg(1)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    if let Some(second) = instance.arg(6).and_then(Value::as_str) {
        match equation.as_deref() {
            Some(first) if first != second => {
                losses.push(AlibreLossCode::HistoryParameterEquationAssumed.note(format!(
                    "parameter {name} states the equation {first:?} and the second text {second:?}; the first is read"
                )));
            }
            None if !second.is_empty() => {
                losses.push(AlibreLossCode::HistoryParameterEquationUnmapped.note(format!(
                    "parameter {name} states no equation and the second text {second:?}, which is not read; the parameter keeps its value"
                )));
            }
            _ => {}
        }
    }
    let (kind, value) = match instance.name.as_str() {
        "DOUBLEPARAMETER" => {
            let number = instance
                .arg(11)
                .and_then(Value::as_real)
                .ok_or_else(|| bad("a DOUBLEPARAMETER has no value"))?;
            match instance.arg(5).and_then(Value::as_int) {
                Some(UNITLESS_CODE) => (ParameterKind::Real, number),
                Some(LENGTH_CODE) => (ParameterKind::Length, number * CM_TO_MM),
                code => {
                    let code = code.map_or_else(
                        || "no unit code".to_owned(),
                        |code| format!("the unit code {code}"),
                    );
                    losses.push(AlibreLossCode::HistoryParameterUnitAssumed.note(format!(
                        "parameter {name} is a DOUBLEPARAMETER with {code}; it is read as a length in centimetres"
                    )));
                    (ParameterKind::Length, number * CM_TO_MM)
                }
            }
        }
        "INTEGERPARAMETER" => {
            let number = instance
                .arg(11)
                .and_then(Value::as_int)
                .ok_or_else(|| bad("an INTEGERPARAMETER has no value"))?;
            let real = instance
                .arg(11)
                .and_then(Value::as_real)
                .ok_or_else(|| bad("an INTEGERPARAMETER has no value"))?;
            (ParameterKind::Integer(number), real)
        }
        "ANGLEPARAMETER" => {
            let angle = reference(instance, 11, "an ANGLEPARAMETER has no angle")?;
            let angle = part
                .of(angle, "ANGLEUV")
                .ok_or_else(|| bad("an angle value is not an ANGLEUV"))?;
            (
                ParameterKind::Angle,
                angle
                    .arg(0)
                    .and_then(Value::as_real)
                    .ok_or_else(|| bad("an ANGLEUV has no value"))?,
            )
        }
        _ => return Err(bad("a parameter reference names another record")),
    };
    Ok(Parameter {
        record,
        name,
        guid,
        kind,
        equation,
        value,
    })
}

impl<'a> Reader<'a> {
    fn get(&self, id: u32, name: &str, what: &str) -> Result<&'a Instance, CodecError> {
        self.part.of(id, name).ok_or_else(|| bad(what))
    }

    fn parameter(&mut self, record: u32) -> Result<usize, CodecError> {
        if let Some(&at) = self.parameter_at.get(&record) {
            return Ok(at);
        }
        let parameter = read_parameter(self.part, record, &mut self.history.losses)?;
        let at = self.history.parameters.len();
        self.parameter_at.insert(record, at);
        self.history.parameters.push(parameter);
        Ok(at)
    }

    fn end(&mut self, record: u32) -> Result<End, CodecError> {
        let end = self
            .part
            .get(record)
            .ok_or_else(|| bad("an end condition names no record"))?;
        match end.name.as_str() {
            "BLINDENDCONDITION" => {
                let depth = reference(end, 3, "a BLINDENDCONDITION has no depth")?;
                Ok(End::Blind(self.parameter(depth)?))
            }
            "THROUGHALLENDCONDITION" => Ok(End::ThroughAll),
            _ => Err(bad("an end condition is not blind or through-all")),
        }
    }

    fn unmapped(&mut self, name: &str, state: &str) -> Operation {
        self.history
            .losses
            .push(AlibreLossCode::HistoryOperationUnmapped.note(format!(
                "state {state} holds the operation record {name}, which the history does not map"
            )));
        Operation::Unmapped(name.to_owned())
    }

    fn spatial_sketch(&mut self, design: &Instance) -> Result<SpatialSketch, CodecError> {
        let mut sketch = SpatialSketch {
            record: design.id,
            name: design
                .arg(0)
                .and_then(Value::as_str)
                .ok_or_else(|| bad("a DESIGNSKETCHXYZ has no name"))?
                .to_owned(),
            entities: Vec::new(),
        };
        let source = self.get(
            reference(design, 1, "a DESIGNSKETCHXYZ has no sketch")?,
            "SKETCHXYZ",
            "a spatial sketch is not a SKETCHXYZ",
        )?;
        let primitives = source
            .arg(1)
            .and_then(Value::refs)
            .ok_or_else(|| bad("a SKETCHXYZ has no primitive list"))?;
        let mut points = BTreeMap::new();
        for id in primitives {
            let primitive = self.get_any(id)?;
            if primitive.name != "FIGUREPRIMITIVEXYZ" {
                self.history
                    .losses
                    .push(AlibreLossCode::HistorySpatialGeometryUnmapped.note(format!(
                        "spatial sketch primitive record {} is not mapped",
                        primitive.name
                    )));
                continue;
            }
            let geometry = self.get_any(reference(
                primitive,
                2,
                "a spatial primitive has no geometry",
            )?)?;
            match geometry.name.as_str() {
                "LINEXYZ" => {
                    let start = mm3(&point(
                        self.part,
                        reference(geometry, 1, "a LINEXYZ has no start")?,
                        3,
                    )?);
                    let vector = self.get(
                        reference(geometry, 2, "a LINEXYZ has no vector")?,
                        "VECTOR",
                        "a LINEXYZ vector has another class",
                    )?;
                    let direction = direction3(
                        self.part,
                        reference(vector, 1, "a VECTOR has no direction")?,
                    )?;
                    let length = vector
                        .arg(2)
                        .and_then(Value::as_real)
                        .ok_or_else(|| bad("a VECTOR has no length"))?
                        * CM_TO_MM;
                    let end = std::array::from_fn(|i| start[i] + direction[i] * length);
                    sketch
                        .entities
                        .push((id, SpatialCurve::Line { start, end }));
                }
                other => {
                    self.history
                        .losses
                        .push(AlibreLossCode::HistorySpatialGeometryUnmapped.note(format!(
                            "spatial sketch geometry record {other} is not mapped"
                        )));
                }
            }
            for id in primitive
                .arg(1)
                .and_then(Value::refs)
                .ok_or_else(|| bad("a FIGUREPRIMITIVEXYZ has no point list"))?
            {
                let record = self.get_any(id)?;
                if record.name == "REFERENCEPOINTXYZ" {
                    let at = mm3(&point(
                        self.part,
                        reference(record, 2, "a REFERENCEPOINTXYZ has no point")?,
                        3,
                    )?);
                    points.insert(id, at);
                } else {
                    self.history
                        .losses
                        .push(AlibreLossCode::HistorySpatialGeometryUnmapped.note(format!(
                            "spatial sketch point record {} is not mapped",
                            record.name
                        )));
                }
            }
        }
        sketch.entities.extend(
            points
                .into_iter()
                .map(|(id, at)| (id, SpatialCurve::Point(at))),
        );
        let context = self.get(
            reference(source, 4, "a SKETCHXYZ has no constraint context")?,
            "CONSTRAINTCONTEXTXYZ",
            "a spatial constraint context has another class",
        )?;
        for id in context
            .arg(0)
            .and_then(Value::refs)
            .ok_or_else(|| bad("a CONSTRAINTCONTEXTXYZ has no constraint list"))?
        {
            let record = self.get_any(id)?;
            self.history
                .losses
                .push(
                    AlibreLossCode::HistorySpatialConstraintUnmapped.note(format!(
                        "spatial sketch constraint record {} is not mapped",
                        record.name
                    )),
                );
        }
        Ok(sketch)
    }

    fn sketch(&mut self, sketch: &Instance) -> Result<Sketch, CodecError> {
        let name = sketch
            .arg(0)
            .and_then(Value::as_str)
            .ok_or_else(|| bad("a DESIGNSKETCH has no name"))?
            .to_owned();
        let frame = frame(
            self.part,
            reference(sketch, 3, "a DESIGNSKETCH has no plane")?,
        )?;
        let proxy = self.get(
            reference(sketch, 1, "a DESIGNSKETCH has no target")?,
            "OPERATIONTARGETPROXY",
            "a sketch target is not an OPERATIONTARGETPROXY",
        )?;
        let target = reference(proxy, 1, "a target proxy has no target")?;
        let support = match self.part.get(target) {
            Some(record)
                if matches!(
                    record.name.as_str(),
                    "DESIGNPRIMARYPLANE" | "DESIGNASSOCIATEDPLANE"
                ) =>
            {
                Support::Plane(
                    *self
                        .plane_at
                        .get(&target)
                        .ok_or_else(|| bad("a sketch lies on a plane that no state defines"))?,
                )
            }
            Some(record) if record.name == "TOPOLOGYSIGNATURE" => Support::Face(
                record
                    .arg(0)
                    .and_then(Value::as_str)
                    .ok_or_else(|| bad("a TOPOLOGYSIGNATURE has no text"))?
                    .to_owned(),
            ),
            _ => return Err(bad("a sketch target is neither a plane nor a face")),
        };
        let block = self.get(
            reference(sketch, 2, "a DESIGNSKETCH has no block")?,
            "BLOCKDEFINITION",
            "a sketch block is not a BLOCKDEFINITION",
        )?;
        let axes = [
            (reference(block, 9, "a block has no x axis")?, SketchAxis::X),
            (
                reference(block, 10, "a block has no y axis")?,
                SketchAxis::Y,
            ),
        ];
        let mut out = Sketch {
            record: sketch.id,
            name,
            frame,
            support,
            primitives: Vec::new(),
            points: Vec::new(),
            constraints: Vec::new(),
        };
        let mut owner_of = BTreeMap::new();
        for (position, primitive) in (1_u32..).zip(
            block
                .arg(1)
                .and_then(Value::refs)
                .ok_or_else(|| bad("a block has no primitives"))?,
        ) {
            let primitive = self.get(
                primitive,
                "BLOCKPRIMITIVE",
                "a block member is not a BLOCKPRIMITIVE",
            )?;
            for member in primitive.arg(0).and_then(Value::refs).unwrap_or_default() {
                owner_of.insert(member, primitive.id);
            }
            let geometry = reference(primitive, 1, "a BLOCKPRIMITIVE has no geometry")?;
            let number = (primitive.arg(3).and_then(Value::as_int) == Some(i64::from(position)))
                .then_some(position);
            self.primitive(&mut out, primitive, geometry, number)?;
        }
        let context = self.get(
            reference(block, 8, "a block has no constraint context")?,
            "CONSTRAINTCONTEXTUV",
            "a block context is not a CONSTRAINTCONTEXTUV",
        )?;
        let points = Sketch::point_index(&out.points);
        let geometry = Geometry::new(&points, &out.primitives);
        for constraint in context.arg(0).and_then(Value::refs).unwrap_or_default() {
            let read = match self.constraint(constraint, &points, &owner_of, &axes)? {
                Read::Mapped(mapped) => geometry
                    .refuses(&mapped)
                    .map_or(Read::Mapped(mapped), Read::Unmapped),
                Read::Implied { kind, point } => geometry
                    .refuses_own_point(kind, point)
                    .map_or(Read::Implied { kind, point }, Read::Unmapped),
                unmapped @ Read::Unmapped(_) => unmapped,
            };
            match read {
                Read::Mapped(constraint) => out.constraints.push(constraint),
                Read::Implied { .. } => {}
                Read::Unmapped(reason) => self.history.losses.push(
                    AlibreLossCode::HistoryConstraintUnmapped.note(format!(
                        "sketch {} holds the constraint record #{constraint} ({}, kind {:?}), which the history does not map: {reason}",
                        out.name,
                        self.part.get(constraint).map_or("missing", |record| record.name.as_str()),
                        self.part.get(constraint).and_then(|record| record.arg(2)).and_then(Value::as_int)
                    )),
                ),
            }
        }
        Ok(out)
    }

    /// The circular arc of a complex instance that holds a single rational
    /// quadratic Bezier span with the form `.CIRCULAR_ARC.`, with the flag
    /// that the stored direction runs clockwise. The error names what is not
    /// a single-span circular arc.
    fn arc(&self, geometry: &Instance) -> Result<(Curve, bool), String> {
        const PARTS: [&str; 7] = [
            "BOUNDED_CURVE",
            "B_SPLINE_CURVE",
            "B_SPLINE_CURVE_WITH_KNOTS",
            "CURVE",
            "GEOMETRIC_REPRESENTATION_ITEM",
            "RATIONAL_B_SPLINE_CURVE",
            "REPRESENTATION_ITEM",
        ];
        if let Some((name, _)) = geometry
            .parts
            .iter()
            .find(|(name, _)| !PARTS.contains(&name.as_str()))
        {
            return Err(format!(
                "the partial record {name} is not of a B-spline curve"
            ));
        }
        let (Some(curve), Some(knots), Some(weights)) = (
            geometry.part("B_SPLINE_CURVE"),
            geometry.part("B_SPLINE_CURVE_WITH_KNOTS"),
            geometry.part("RATIONAL_B_SPLINE_CURVE"),
        ) else {
            return Err("it is not a rational B-spline curve with knots".to_owned());
        };
        let form = curve.get(2).and_then(|form| match form {
            Value::Enum(word) => Some(word.as_str()),
            _ => None,
        });
        let controls = curve.get(1).and_then(Value::refs).unwrap_or_default();
        if curve.first().and_then(Value::as_int) != Some(2)
            || controls.len() != 3
            || form != Some("CIRCULAR_ARC")
            || curve.get(3).and_then(Value::as_logical) != Some(false)
        {
            return Err("it is not one open quadratic span of the form CIRCULAR_ARC".to_owned());
        }
        let multiplicities: Option<Vec<i64>> = knots
            .first()
            .and_then(Value::as_list)
            .map(|list| list.iter().filter_map(Value::as_int).collect());
        let values: Option<Vec<f64>> = knots
            .get(1)
            .and_then(Value::as_list)
            .map(|list| list.iter().filter_map(Value::as_real).collect());
        let single_span = multiplicities.as_deref() == Some(&[3, 3][..])
            && values
                .as_deref()
                .is_some_and(|values| values.len() == 2 && values[0] < values[1]);
        if !single_span {
            return Err("it has more than one span".to_owned());
        }
        let weights: Vec<f64> = weights
            .first()
            .and_then(Value::as_list)
            .map(|list| list.iter().filter_map(Value::as_real).collect())
            .unwrap_or_default();
        let &[first, shoulder, last] = weights.as_slice() else {
            return Err("it does not hold three weights".to_owned());
        };
        if (first - 1.0).abs() > ARC_TOLERANCE
            || (last - 1.0).abs() > ARC_TOLERANCE
            || !(shoulder > 0.0 && shoulder < 1.0)
        {
            return Err("its weights are not 1, w, 1 with 0 < w < 1".to_owned());
        }
        let mut points = [[0.0; 2]; 3];
        for (slot, id) in points.iter_mut().zip(&controls) {
            *slot = point(self.part, *id, 2)
                .map(|values| mm2(&values))
                .map_err(|_| "a control point is not a CARTESIAN_POINT".to_owned())?;
        }
        let [p0, p1, p2] = points;
        let mid = [f64::midpoint(p0[0], p2[0]), f64::midpoint(p0[1], p2[1])];
        let half = ((p2[0] - p0[0]).powi(2) + (p2[1] - p0[1]).powi(2)).sqrt() / 2.0;
        let lift = [mid[0] - p1[0], mid[1] - p1[1]];
        let height = (lift[0] * lift[0] + lift[1] * lift[1]).sqrt();
        if !(half > 0.0 && height > 0.0) {
            return Err("its control points are degenerate".to_owned());
        }
        // The shoulder of a circular arc of half angle a lies at the tangent
        // length from both ends and has the weight cos a, where tan a is the
        // height of the shoulder over the half chord.
        let slant = half * half + height * height;
        if (shoulder * shoulder - half * half / slant).abs() > ARC_TOLERANCE {
            return Err("its middle weight does not state a circular arc".to_owned());
        }
        let reach = slant / height;
        let center = [
            p1[0] + lift[0] / height * reach,
            p1[1] + lift[1] / height * reach,
        ];
        let radius = half * slant.sqrt() / height;
        let distance = |p: Vec2| ((p[0] - center[0]).powi(2) + (p[1] - center[1]).powi(2)).sqrt();
        if !(radius.is_finite() && radius > 0.0)
            || (distance(p0) - radius).abs() > ARC_TOLERANCE * radius
            || (distance(p2) - radius).abs() > ARC_TOLERANCE * radius
        {
            return Err("its end points do not lie on one circle".to_owned());
        }
        let turn =
            (p0[0] - center[0]) * (p2[1] - center[1]) - (p0[1] - center[1]) * (p2[0] - center[0]);
        let clockwise = turn < 0.0;
        let (start, end) = if clockwise { (p2, p0) } else { (p0, p2) };
        Ok((
            Curve::Arc {
                center,
                radius,
                start,
                end,
            },
            clockwise,
        ))
    }

    fn primitive(
        &mut self,
        sketch: &mut Sketch,
        primitive: &Instance,
        geometry: u32,
        number: Option<u32>,
    ) -> Result<(), CodecError> {
        let geometry = self
            .part
            .get(geometry)
            .ok_or_else(|| bad("a BLOCKPRIMITIVE names no geometry record"))?;
        let mut arc_reversed = false;
        let curve = match geometry.name.as_str() {
            "" if geometry.is_complex() => match self.arc(geometry) {
                Ok((curve, reversed)) => {
                    arc_reversed = reversed;
                    curve
                }
                Err(reason) => {
                    self.history
                        .losses
                        .push(AlibreLossCode::HistorySketchGeometryUnmapped.note(format!(
                        "sketch {} holds the complex geometry record #{} ({}), which the history does not map as a circular arc: {reason}",
                        sketch.name,
                        geometry.id,
                        geometry.label()
                    )));
                    return Ok(());
                }
            },
            "LINE" => {
                let start = mm2(&point(
                    self.part,
                    reference(geometry, 1, "a LINE has no start")?,
                    2,
                )?);
                let vector = self.get(
                    reference(geometry, 2, "a LINE has no vector")?,
                    "VECTOR",
                    "a LINE vector is not a VECTOR",
                )?;
                let direction = direction2(
                    self.part,
                    reference(vector, 1, "a VECTOR has no direction")?,
                )?;
                let length = vector
                    .arg(2)
                    .and_then(Value::as_real)
                    .ok_or_else(|| bad("a VECTOR has no length"))?
                    * CM_TO_MM;
                Curve::Line {
                    start,
                    end: [
                        start[0] + direction[0] * length,
                        start[1] + direction[1] * length,
                    ],
                }
            }
            "CIRCLE" => {
                let placement = self.get(
                    reference(geometry, 1, "a CIRCLE has no placement")?,
                    "AXIS2_PLACEMENT_2D",
                    "a CIRCLE placement is not an AXIS2_PLACEMENT_2D",
                )?;
                let center = mm2(&point(
                    self.part,
                    reference(placement, 1, "a placement has no location")?,
                    2,
                )?);
                let radius = geometry
                    .arg(2)
                    .and_then(Value::as_real)
                    .ok_or_else(|| bad("a CIRCLE has no radius"))?
                    * CM_TO_MM;
                Curve::Circle { center, radius }
            }
            "NODEUV" => Curve::Point(mm2(&point(
                self.part,
                reference(geometry, 1, "a NODEUV has no point")?,
                2,
            )?)),
            other => {
                self.history
                    .losses
                    .push(AlibreLossCode::HistorySketchGeometryUnmapped.note(format!(
                    "sketch {} holds the geometry record {other}, which the history does not map",
                    sketch.name
                )));
                return Ok(());
            }
        };
        sketch.primitives.push(Primitive {
            record: primitive.id,
            curve,
            number,
        });
        for member in primitive.arg(0).and_then(Value::refs).unwrap_or_default() {
            let Some(reference) = self.part.of(member, "REFERENCEPOINTUV") else {
                continue;
            };
            let position = mm2(&point(
                self.part,
                self::reference(reference, 2, "a REFERENCEPOINTUV has no position")?,
                2,
            )?);
            let mut owner = None;
            for dependent in reference.arg(3).and_then(Value::refs).unwrap_or_default() {
                let dependent = self.get(
                    dependent,
                    "REFERENCEDEPENDENTUV",
                    "a point dependent is not a REFERENCEDEPENDENTUV",
                )?;
                if self::reference(dependent, 0, "a dependent has no owner")? != geometry.id {
                    continue;
                }
                owner = match (
                    geometry.name.as_str(),
                    dependent.arg(1).and_then(Value::as_int),
                ) {
                    ("LINE", Some(0)) => Some((primitive.id, PointRole::Start)),
                    ("LINE", Some(1)) => Some((primitive.id, PointRole::End)),
                    ("CIRCLE", Some(0)) => Some((primitive.id, PointRole::Center)),
                    ("", Some(0)) if geometry.is_complex() => {
                        Some((primitive.id, PointRole::Center))
                    }
                    ("", Some(2)) if geometry.is_complex() => Some((
                        primitive.id,
                        if arc_reversed {
                            PointRole::End
                        } else {
                            PointRole::Start
                        },
                    )),
                    ("", Some(3)) if geometry.is_complex() => Some((
                        primitive.id,
                        if arc_reversed {
                            PointRole::Start
                        } else {
                            PointRole::End
                        },
                    )),
                    _ => None,
                };
            }
            if owner.is_some() {
                sketch.points.push(SketchPoint {
                    record: member,
                    position,
                    owner,
                });
            }
        }
        Ok(())
    }

    fn constraint(
        &self,
        record: u32,
        points: &BTreeMap<u32, &SketchPoint>,
        owner_of: &BTreeMap<u32, u32>,
        axes: &[(u32, SketchAxis); 2],
    ) -> Result<Read, CodecError> {
        let pair = self.get_any(record)?;
        if pair.name == "CONSTRAINTDISTANCEUV" {
            let members = pair.arg(0).and_then(Value::refs).unwrap_or_default();
            let value = pair.arg(2).and_then(Value::as_real);
            if let ([a, b], Some(value)) = (members.as_slice(), value) {
                let point = |id| points.get(&id).copied();
                if let (Some(pa), Some(pb)) = (point(*a), point(*b)) {
                    let value = value * CM_TO_MM;
                    let measured =
                        (pb.position[0] - pa.position[0]).hypot(pb.position[1] - pa.position[1]);
                    if value.is_finite() && (measured - value).abs() <= SKETCH_DISTANCE_TOLERANCE_MM
                    {
                        return Ok(Read::Mapped(Constraint::Distance {
                            record,
                            a: *a,
                            b: *b,
                            value,
                        }));
                    }
                }
            }
            return Ok(Read::Unmapped(
                "CONSTRAINTDISTANCEUV needs two decoded point entities and a finite aligned distance that agrees with their separation",
            ));
        }
        if pair.name != "CONSTRAINTPAIRUV" {
            return Ok(Read::Unmapped("the constraint class has no reader"));
        }
        let members = pair
            .arg(0)
            .and_then(Value::refs)
            .ok_or_else(|| bad("a CONSTRAINTPAIRUV has no members"))?;
        let (Some(kind), [a, b]) = (pair.arg(2).and_then(Value::as_int), members.as_slice()) else {
            return Ok(Read::Unmapped(
                "the pair kind or operands have no mapped relation",
            ));
        };
        let point = |id: u32| points.get(&id).copied();
        let axis_of = |id: u32| {
            axes.iter()
                .find(|(axis, _)| *axis == id)
                .map(|(_, axis)| *axis)
        };
        let binds = |p: u32, q: u32| {
            point(p)
                .and_then(|point| point.owner)
                .is_some_and(|(owner, _)| owner_of.get(&q) == Some(&owner))
        };
        let line_of = |id: u32| {
            self.part.of(id, "REFERENCEAXISUV")?;
            owner_of.get(&id)
        };
        Ok(match kind {
            6 if point(*a).is_some() && point(*b).is_some() => {
                Read::Mapped(Constraint::Coincident {
                    record,
                    a: *a,
                    b: *b,
                })
            }
            2 | 6 if binds(*a, *b) => Read::Implied { kind, point: *a },
            2 | 6 if binds(*b, *a) => Read::Implied { kind, point: *b },
            4 => match (axis_of(*a), axis_of(*b)) {
                (Some(axis), None) => line_of(*b).map_or(
                    Read::Unmapped("the pair kind or operands have no mapped relation"),
                    |line| {
                        Read::Mapped(Constraint::Parallel {
                            record,
                            line: *line,
                            axis,
                        })
                    },
                ),
                (None, Some(axis)) => line_of(*a).map_or(
                    Read::Unmapped("the pair kind or operands have no mapped relation"),
                    |line| {
                        Read::Mapped(Constraint::Parallel {
                            record,
                            line: *line,
                            axis,
                        })
                    },
                ),
                _ => Read::Unmapped("the pair kind or operands have no mapped relation"),
            },
            _ => Read::Unmapped("the pair kind or operands have no mapped relation"),
        })
    }
}

enum Read {
    Mapped(Constraint),
    Implied { kind: i64, point: u32 },
    Unmapped(&'static str),
}

pub(crate) fn missing_references(part: &Part21) -> Option<LossNote> {
    let missing = part.missing_references();
    if missing.is_empty() {
        return None;
    }
    Some(AlibreLossCode::HistoryReferenceMissing.note(format!(
        "the STEP_DATA stream refers to {} instance number(s) that no statement that reads states: {}",
        missing.len(),
        NamedCount::of(missing.iter().map(|(id, from)| format!("#{id} from #{from}")))
    )))
}

pub(crate) fn read(part: &Part21) -> Result<Option<History>, CodecError> {
    if !part.is_alibre() {
        return Ok(None);
    }
    let mut contexts = part
        .instances
        .values()
        .filter(|instance| instance.name == "DESIGNPARTSTATECONTEXT");
    let Some(context) = contexts.next() else {
        return Ok(None);
    };
    if contexts.next().is_some() {
        return Err(bad("the stream holds more than one part state context"));
    }
    let states = context
        .arg(0)
        .and_then(Value::refs)
        .ok_or_else(|| bad("the part state context lists no states"))?;
    let mut reader = Reader {
        part,
        parameter_at: BTreeMap::new(),
        sketch_at: BTreeMap::new(),
        plane_at: BTreeMap::new(),
        axis_at: BTreeMap::new(),
        history: History {
            document_subtype: document_subtype(part),
            display_units: display_units(part),
            losses: missing_references(part).into_iter().collect(),
            ..History::default()
        },
    };
    for table in part
        .instances
        .values()
        .filter(|instance| instance.name == "PARAMETERTABLE")
    {
        let parameters = table
            .arg(0)
            .and_then(Value::refs)
            .ok_or_else(|| bad("a PARAMETERTABLE has no list of references"))?;
        for parameter in parameters {
            reader.parameter(parameter)?;
        }
    }
    let mut unread = Vec::new();
    let mut disagree = Vec::new();
    let mut indexed = 0_i64;
    for (at, id) in states.iter().enumerate() {
        match reader.state(*id) {
            Ok((state, operation, feature)) => {
                let expected = if reader.carries_index(operation) {
                    indexed += 1;
                    indexed
                } else {
                    0
                };
                let stored = state.arg(1).and_then(Value::as_int);
                if stored != Some(expected) {
                    disagree.push(format!(
                        "state {} at position {at} stores index {} where position implies {expected}",
                        feature.name,
                        stored.map_or_else(|| "none".to_owned(), |index| index.to_string()),
                    ));
                }
                let target = operation.arg(1).and_then(Value::as_ref);
                let next = reader.history.features.len();
                match (operation.name.as_str(), target) {
                    ("DEFINESKETCHOPERATION", Some(sketch)) => {
                        reader.sketch_at.insert(sketch, next);
                    }
                    ("DESIGNPLANEOPERATION", Some(plane)) => {
                        reader.plane_at.insert(plane, next);
                    }
                    ("DESIGNAXISOPERATION", Some(axis)) => {
                        reader.axis_at.insert(axis, next);
                    }
                    _ => {}
                }
                if let Some(index) = u32::try_from(expected).ok().filter(|index| *index > 0) {
                    reader.history.indexed.insert(index, next);
                }
                reader.history.features.push(feature);
            }
            Err(CodecError::Malformed(reason)) => {
                unread.push(format!("record #{id} at position {at}: {reason}"));
                reader
                    .history
                    .first_unread
                    .get_or_insert(reader.history.features.len());
            }
            Err(error) => return Err(error),
        }
    }
    if !unread.is_empty() {
        reader
            .history
            .losses
            .push(AlibreLossCode::HistoryStateUnread.note(aggregate(
                "states of the history are not read, and the features that depend on them follow",
                &unread,
            )));
    }
    if !disagree.is_empty() {
        reader
            .history
            .losses
            .push(AlibreLossCode::HistoryStateIndexMismatch.note(aggregate(
                "states store an index that disagrees with their position in the state list; the list orders the features",
                &disagree,
            )));
    }
    Ok(Some(reader.history))
}

/// One message for `entries`: the count, then the first of them.
fn aggregate(what: &str, entries: &[String]) -> String {
    format!(
        "{} {what}: {}",
        entries.len(),
        NamedCount::of(entries).separated("; ")
    )
}

impl<'a> Reader<'a> {
    fn state(&mut self, id: u32) -> Result<(&'a Instance, &'a Instance, Feature), CodecError> {
        let state = self.get(id, "DESIGNSTATE", "a state is not a DESIGNSTATE")?;
        let operation = self.get_any(reference(state, 2, "a state has no operation")?)?;
        let feature = self.feature(state, operation)?;
        Ok((state, operation, feature))
    }

    fn carries_index(&self, operation: &Instance) -> bool {
        if operation.name == "DEFINESKETCHOPERATION" {
            return false;
        }
        let principal = operation
            .arg(1)
            .and_then(Value::as_ref)
            .and_then(|target| self.part.get(target))
            .is_some_and(|target| target.name.starts_with("DESIGNPRIMARY"));
        !principal
    }

    fn get_any(&self, id: u32) -> Result<&'a Instance, CodecError> {
        self.part
            .get(id)
            .ok_or_else(|| bad("a reference names no record"))
    }

    fn sketch_feature(&self, record: u32) -> Result<usize, CodecError> {
        self.sketch_at
            .get(&record)
            .copied()
            .ok_or_else(|| bad("an operation names a sketch that no state defines"))
    }

    fn sweep_sketch(&mut self, record: u32, role: &str) -> Result<usize, CodecError> {
        let spatial = (role == "path")
            .then(|| {
                self.history.features.iter().position(|feature| {
                    let Operation::SpatialSketch(sketch) = &feature.operation else {
                        return false;
                    };
                    if sketch.record != record {
                        return false;
                    }
                    let primitives = self
                        .part
                        .get(record)
                        .and_then(|design| design.arg(1))
                        .and_then(Value::as_ref)
                        .and_then(|id| self.part.get(id))
                        .and_then(|source| source.arg(1))
                        .and_then(Value::refs)
                        .unwrap_or_default();
                    !primitives.is_empty()
                        && primitives.iter().all(|id| {
                            self.part
                                .get(*id)
                                .filter(|primitive| primitive.name == "FIGUREPRIMITIVEXYZ")
                                .and_then(|primitive| primitive.arg(2))
                                .and_then(Value::as_ref)
                                .and_then(|id| self.part.get(id))
                                .is_some_and(|geometry| geometry.name == "LINEXYZ")
                        })
                })
            })
            .flatten();
        spatial
            .map_or_else(|| self.sketch_feature(record), Ok)
            .inspect_err(|_| {
                let class = self
                    .part
                    .get(record)
                    .map_or("missing record", |item| item.name.as_str());
                self.history
                    .losses
                    .push(AlibreLossCode::HistorySweepSketchUnresolved.note(format!(
                        "sweep {role} record #{record} ({class}) has no decoded sketch state"
                    )));
            })
    }

    fn feature(&mut self, state: &Instance, operation: &Instance) -> Result<Feature, CodecError> {
        let name = state
            .arg(0)
            .and_then(Value::as_str)
            .ok_or_else(|| bad("a state has no name"))?
            .to_owned();
        let part = self.part;
        let target = operation.arg(1).and_then(Value::as_ref);
        let record = |index: usize, what: &str| reference(operation, index, what);
        let kind = match operation.name.as_str() {
            "DESIGNPOINTOPERATION" => {
                let point_record = self.get(
                    target.ok_or_else(|| bad("a point operation has no point"))?,
                    "DESIGNPRIMARYPOINT",
                    "a point operation names another record",
                )?;
                Operation::Origin(mm3(&point(
                    part,
                    reference(point_record, 2, "a point has no location")?,
                    3,
                )?))
            }
            "DESIGNAXISOPERATION" => {
                let axis = self.get(
                    target.ok_or_else(|| bad("an axis operation has no axis"))?,
                    "DESIGNPRIMARYAXIS",
                    "an axis operation names another record",
                )?;
                let (origin, direction) =
                    self.axis1(reference(axis, 2, "an axis has no placement")?)?;
                Operation::Axis { origin, direction }
            }
            "DESIGNPLANEOPERATION" => {
                let plane_id = target.ok_or_else(|| bad("a plane operation has no plane"))?;
                let plane = self.get_any(plane_id)?;
                let frame = frame(part, reference(plane, 2, "a plane has no placement")?)?;
                match plane.name.as_str() {
                    "DESIGNPRIMARYPLANE" => Operation::Plane { frame },
                    "DESIGNASSOCIATEDPLANE" => {
                        let producer = self.get(
                            reference(plane, 3, "an associated plane has no producer")?,
                            "OFFSETPLANEPRODUCER",
                            "an associated plane producer is not an OFFSETPLANEPRODUCER",
                        )?;
                        let base = self.get(
                            reference(producer, 0, "a producer has no base")?,
                            "OPERATIONTARGETPROXY",
                            "a producer base is not an OPERATIONTARGETPROXY",
                        )?;
                        let base_plane = reference(base, 1, "a proxy has no target")?;
                        let base = *self.plane_at.get(&base_plane).ok_or_else(|| {
                            bad("an offset plane lies on a plane that no state defines")
                        })?;
                        let offset =
                            self.parameter(reference(producer, 1, "a producer has no offset")?)?;
                        Operation::OffsetPlane {
                            base,
                            offset,
                            frame,
                        }
                    }
                    other => self.unmapped(other, &name),
                }
            }
            "DEFINESKETCHXYZOPERATION" => {
                let sketch = self.get(
                    target.ok_or_else(|| bad("a spatial sketch operation has no sketch"))?,
                    "DESIGNSKETCHXYZ",
                    "a spatial sketch operation names another record",
                )?;
                Operation::SpatialSketch(Box::new(self.spatial_sketch(sketch)?))
            }
            "DEFINESKETCHOPERATION" => {
                let sketch = self.get(
                    target.ok_or_else(|| bad("a sketch operation has no sketch"))?,
                    "DESIGNSKETCH",
                    "a sketch operation names another record",
                )?;
                let sketch = self.sketch(sketch)?;
                Operation::Sketch(Box::new(sketch))
            }
            "EXTRUDESKETCHOPERATION" => {
                let sketch = self.sketch_feature(record(2, "an extrusion has no sketch")?)?;
                let condition = self.get(
                    record(3, "an extrusion has no end condition")?,
                    "BLINDENDCONDITION",
                    "an extrusion end condition is not a BLINDENDCONDITION",
                )?;
                let depth = reference(condition, 3, "an end condition has no depth")?;
                let reversed = condition
                    .arg(2)
                    .and_then(Value::as_logical)
                    .ok_or_else(|| bad("an end condition has no direction flag"))?;
                let end = End::Blind(self.parameter(depth)?);
                self.dimension_annotations(operation, &name, Some(sketch));
                Operation::Extrude {
                    cut: match operation.arg(1) {
                        Some(Value::Int(0)) => Some(false),
                        Some(Value::Int(1)) => Some(true),
                        _ => None,
                    },
                    sketch,
                    end,
                    reversed,
                }
            }
            "REVOLVESKETCHOPERATION" => {
                let sketch = self.sketch_feature(record(2, "a revolution has no sketch")?)?;
                let (axis_origin, axis_direction) =
                    self.axis1(record(7, "a revolution has no axis placement")?)?;
                let proxy = self.get(
                    record(3, "a revolution has no axis target")?,
                    "OPERATIONTARGETPROXY",
                    "a revolution axis target is not an OPERATIONTARGETPROXY",
                )?;
                let axis_feature = self
                    .axis_at
                    .get(&reference(proxy, 1, "a proxy has no target")?)
                    .copied();
                let condition = self.get(
                    record(8, "a revolution has no end condition")?,
                    "BLINDANGLEENDCONDITION",
                    "a revolution end condition is not a BLINDANGLEENDCONDITION",
                )?;
                let angle =
                    self.parameter(reference(condition, 1, "an end condition has no angle")?)?;
                self.dimension_annotations(operation, &name, None);
                Operation::Revolve {
                    sketch,
                    axis_origin,
                    axis_direction,
                    axis_feature,
                    angle,
                }
            }
            "FILLETOPERATION" => {
                let list = |index: usize| match operation.arg(index) {
                    None | Some(Value::Null) => Some(Vec::new()),
                    Some(value) => value.refs(),
                };
                let (Some(start), Some(end)) = (list(3), list(4)) else {
                    return Err(bad("a fillet radius list holds a non-reference"));
                };
                let radii = match (
                    operation.arg(2).and_then(Value::as_ref),
                    &start[..],
                    &end[..],
                ) {
                    (Some(radius), [], []) => Some((self.parameter(radius)?, None)),
                    (None, [start], [end]) => {
                        Some((self.parameter(*start)?, Some(self.parameter(*end)?)))
                    }
                    _ => None,
                };
                match radii {
                    None => self.unmapped(
                        "FILLETOPERATION with a radius form other than one radius or one start radius and one end radius",
                        &name,
                    ),
                    Some((radius, end_radius)) => {
                        let edges = operation
                            .arg(1)
                            .and_then(Value::refs)
                            .ok_or_else(|| bad("a fillet has no edge list"))?;
                        let mut signatures = Vec::with_capacity(edges.len());
                        for edge in edges {
                            let proxy = self.get(
                                edge,
                                "OPERATIONTARGETPROXY",
                                "a fillet edge is not an OPERATIONTARGETPROXY",
                            )?;
                            let target = self.get(
                                reference(proxy, 1, "a proxy has no target")?,
                                "TOPOLOGYSIGNATURE",
                                "a fillet target is not a TOPOLOGYSIGNATURE",
                            )?;
                            signatures.push(
                                target
                                    .arg(0)
                                    .and_then(Value::as_str)
                                    .ok_or_else(|| bad("a fillet signature has no text"))?
                                    .to_owned(),
                            );
                        }
                        Operation::Fillet {
                            radius,
                            end_radius,
                            edge_signatures: signatures,
                        }
                    }
                }
            }
            "CHAMFERDDOPERATION" => {
                let first = self.parameter(record(2, "a chamfer has no first distance")?)?;
                let second = operation
                    .arg(3)
                    .and_then(Value::as_ref)
                    .map(|id| self.parameter(id))
                    .transpose()?;
                let angle = operation
                    .arg(4)
                    .and_then(Value::as_ref)
                    .map(|id| self.parameter(id))
                    .transpose()?;
                let edges = operation
                    .arg(1)
                    .and_then(Value::refs)
                    .ok_or_else(|| bad("a chamfer has no edge list"))?;
                let mut edge_signatures = Vec::with_capacity(edges.len());
                for edge in edges {
                    let proxy = self.get(
                        edge,
                        "OPERATIONTARGETPROXY",
                        "a chamfer edge is not an OPERATIONTARGETPROXY",
                    )?;
                    let target = self.get(
                        reference(proxy, 1, "a proxy has no target")?,
                        "TOPOLOGYSIGNATURE",
                        "a chamfer target is not a TOPOLOGYSIGNATURE",
                    )?;
                    edge_signatures.push(
                        target
                            .arg(0)
                            .and_then(Value::as_str)
                            .ok_or_else(|| bad("a chamfer signature has no text"))?
                            .to_owned(),
                    );
                }
                self.history.losses.push(AlibreLossCode::HistoryChamferSettingsUnmapped.note(
                    format!("state {name} retains chamfer attributes with unresolved side and control semantics"),
                ));
                Operation::Chamfer {
                    first,
                    second,
                    angle,
                    edge_signatures,
                    attributes: operation.args.clone(),
                }
            }
            "HOLEOPERATION" => {
                let sketch = self.sketch_feature(record(2, "a hole has no sketch")?)?;
                let shape = self.get_any(record(3, "a hole has no shape")?)?;
                if !matches!(shape.name.as_str(), "SIMPLEHOLE" | "COUNTERBOREDHOLE") {
                    return Err(bad(&format!(
                        "a hole shape is {}: its diameter and extent fields are not mapped",
                        shape.name
                    )));
                }
                let diameters = shape
                    .arg(1)
                    .and_then(Value::refs)
                    .ok_or_else(|| bad("a SIMPLEHOLE has no diameter"))?;
                let (diameter, head) = match (shape.name.as_str(), diameters.as_slice()) {
                    ("SIMPLEHOLE", [diameter]) => (self.parameter(*diameter)?, None),
                    ("COUNTERBOREDHOLE", [diameter, head_diameter, head_depth]) => {
                        let diameter = self.parameter(*diameter)?;
                        let head = (
                            self.parameter(*head_diameter)?,
                            self.parameter(*head_depth)?,
                        );
                        self.history.losses.push(AlibreLossCode::HistoryHoleShapeAssumed.note(
                            "COUNTERBOREDHOLE parameter list is read as bore diameter, recess diameter, and recess depth in list order"));
                        (diameter, Some(head))
                    }
                    _ => return Err(bad("a hole shape has an unsupported parameter list")),
                };
                let end = self.end(reference(shape, 2, "a SIMPLEHOLE has no end condition")?)?;
                Operation::Hole {
                    sketch,
                    diameter,
                    head,
                    end,
                }
            }
            "LOFTOPERATION" => {
                let sections = operation
                    .arg(2)
                    .and_then(Value::refs)
                    .ok_or_else(|| bad("a loft has no sections"))?
                    .into_iter()
                    .map(|sketch| self.sketch_feature(sketch))
                    .collect::<Result<Vec<_>, _>>()?;
                Operation::Loft {
                    sections,
                    attributes: operation.args.clone(),
                }
            }
            "SWEEPSKETCHOPERATION" => {
                let profile =
                    self.sweep_sketch(record(2, "a sweep has no profile sketch")?, "profile")?;
                let path = operation
                    .arg(3)
                    .and_then(Value::refs)
                    .ok_or_else(|| bad("a sweep has no path sketches"))?
                    .into_iter()
                    .map(|sketch| self.sweep_sketch(sketch, "path"))
                    .collect::<Result<Vec<_>, _>>()?;
                if path.is_empty() {
                    return Err(bad("a sweep names no path sketch"));
                }
                Operation::Sweep {
                    profile,
                    path,
                    attributes: operation.args.clone(),
                    condition: operation
                        .arg(9)
                        .and_then(Value::as_ref)
                        .and_then(|id| self.part.get(id))
                        .map(|record| record.name.clone())
                        .filter(|class| !class.is_empty()),
                }
            }
            other => self.unmapped(other, &name),
        };
        if matches!(
            kind,
            Operation::Extrude { .. } | Operation::Revolve { .. } | Operation::Sweep { .. }
        ) {
            if solid_output_shape(operation, self.part) {
                self.history.solid_outputs.insert(state.id);
            } else {
                self.history
                    .losses
                    .push(AlibreLossCode::HistoryBodyFormUnresolved.note(format!(
                        "state {name} has operation settings outside the proven solid form"
                    )));
            }
        }
        Ok(Feature {
            record: state.id,
            name,
            operation: kind,
        })
    }

    fn dimension_annotation(
        &mut self,
        record: u32,
        profile: Option<usize>,
    ) -> Result<(DimensionAnnotation, Vec<String>), CodecError> {
        let dimension = self.get(record, "DESIGNDIMENSION", "not a DESIGNDIMENSION")?;
        let parameter = reference(dimension, 3, "a dimension has no parameter")?;
        let linear = self.get(
            reference(dimension, 1, "a dimension has no presentation")?,
            "LINEARDIMENSION",
            "a dimension presentation is not linear",
        )?;
        if reference(linear, 2, "a linear dimension has no parameter")? != parameter {
            return Err(bad("dimension parameter references disagree"));
        }
        let plane = frame(
            self.part,
            reference(dimension, 2, "a dimension has no plane")?,
        )?;
        let mut points = [[0.0; 2]; 3];
        for (at, index) in [16, 17, 21].into_iter().enumerate() {
            let value = point(
                self.part,
                reference(linear, index, "a dimension has no point")?,
                2,
            )?;
            points[at] = [value[0] * CM_TO_MM, value[1] * CM_TO_MM];
        }
        let parameter = self.parameter(parameter)?;
        let length = self
            .history
            .parameters
            .get(parameter)
            .filter(|parameter| parameter.kind == ParameterKind::Length)
            .map(|parameter| parameter.value);
        let annotation = DimensionAnnotation {
            feature: self.history.features.len(),
            parameter,
            plane,
            points,
            direction: self.dimension_direction(linear),
            length,
            font: dimension_check::font(self.part, linear).map(str::to_owned),
        };
        let profile = profile.and_then(|at| match &self.history.features[at].operation {
            Operation::Sketch(sketch) => Some(&**sketch),
            _ => None,
        });
        let mut deviations = dimension_check::placement_deviations(&annotation, profile);
        deviations.extend(dimension_check::measurement_deviations(
            self.part, linear, length,
        ));
        Ok((annotation, deviations))
    }

    fn dimension_direction(&self, linear: &Instance) -> Option<Vec2> {
        let axis = self.part.of(linear.arg(18)?.as_ref()?, "OWNEDAXISUV")?;
        let placement = self.part.of(axis.arg(0)?.as_ref()?, "AXIS1_PLACEMENT")?;
        direction2(self.part, placement.arg(2)?.as_ref()?).ok()
    }

    fn dimension_annotations(&mut self, operation: &Instance, state: &str, profile: Option<usize>) {
        let dimensions = match operation.arg(0) {
            None | Some(Value::Null) => return,
            Some(Value::List(dimensions)) => dimensions,
            Some(_) => {
                self.history.losses.push(
                    AlibreLossCode::HistoryDimensionAnnotationUnmapped.note(format!(
                        "state {state}: dimension record unread: the operation dimension list is not a list"
                    )),
                );
                return;
            }
        };
        for dimension in dimensions {
            let result = dimension
                .as_ref()
                .ok_or_else(|| bad("a dimension is not a reference"))
                .and_then(|record| Ok((record, self.dimension_annotation(record, profile)?)));
            let detail = match result {
                Ok((record, (annotation, deviations))) => {
                    self.history
                        .dimension_annotations
                        .entry(record)
                        .or_insert(annotation);
                    if deviations.is_empty() {
                        continue;
                    }
                    format!(
                        "dimension #{record} is stated as stored, and {}",
                        deviations.join("; ")
                    )
                }
                Err(reason) => format!("dimension record unread: {reason}"),
            };
            self.history.losses.push(
                AlibreLossCode::HistoryDimensionAnnotationUnmapped
                    .note(format!("state {state}: {detail}")),
            );
        }
    }

    fn axis1(&self, id: u32) -> Result<(Vec3, Vec3), CodecError> {
        let placement = self.get(
            id,
            "AXIS1_PLACEMENT",
            "an axis placement is not an AXIS1_PLACEMENT",
        )?;
        Ok((
            mm3(&point(
                self.part,
                reference(placement, 1, "a placement has no location")?,
                3,
            )?),
            direction3(
                self.part,
                reference(placement, 2, "a placement has no direction")?,
            )?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::report::Severity;

    #[test]
    fn spatial_sweep_paths_require_only_lines() {
        for geometry in ["LINEXYZ", "ARCXYZ", "BSPLINEXYZ", "UNKNOWNXYZ"] {
            let arena = DecodeArena::new();
            let policy = DecodePolicy::service();
            let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
            let text = format!(
                "DATA;
                #1=DESIGNSKETCHXYZ('path',#2);
                #2=SKETCHXYZ('',(#3,#4),(),(),#7);
                #3=FIGUREPRIMITIVEXYZ((),(),#5);
                #4=FIGUREPRIMITIVEXYZ((),(),#6);
                #5=LINEXYZ($,#8,#9);
                #6={geometry}($,#8,#9);
                #7=CONSTRAINTCONTEXTXYZ((),());
                #8=CARTESIAN_POINT($,(1.,2.,3.));
                #9=VECTOR($,#10,4.);
                #10=DIRECTION($,(0.,0.,1.)); ENDSEC;"
            );
            let part = crate::part21::parse(&ctx, text.as_bytes()).unwrap();
            let mut reader = Reader {
                part: &part,
                parameter_at: BTreeMap::new(),
                sketch_at: BTreeMap::new(),
                plane_at: BTreeMap::new(),
                axis_at: BTreeMap::new(),
                history: History::default(),
            };
            let sketch = reader.spatial_sketch(part.get(1).unwrap()).unwrap();
            reader.history.features.push(Feature {
                record: 11,
                name: "path".to_owned(),
                operation: Operation::SpatialSketch(Box::new(sketch)),
            });
            assert_eq!(
                reader.sweep_sketch(1, "path").is_ok(),
                geometry == "LINEXYZ"
            );
            assert!(reader.sweep_sketch(1, "profile").is_err());
            let unresolved = reader
                .history
                .losses
                .iter()
                .filter(|loss| loss.code == AlibreLossCode::HistorySweepSketchUnresolved.kind())
                .count();
            assert_eq!(unresolved, if geometry == "LINEXYZ" { 1 } else { 2 });
        }
    }

    fn arc_of(
        points: [&str; 3],
        weights: &str,
        form: &str,
        mults: &str,
    ) -> Result<(Curve, bool), String> {
        let text = format!(
            "DATA;#1=CARTESIAN_POINT($,({}));#2=CARTESIAN_POINT($,({}));#3=CARTESIAN_POINT($,({}));\
             #9=(BOUNDED_CURVE() B_SPLINE_CURVE(2,(#1,#2,#3),.{form}.,.F.,.F.) \
             B_SPLINE_CURVE_WITH_KNOTS(({mults}),(0.,1.),.PIECEWISE_BEZIER_KNOTS.) \
             RATIONAL_B_SPLINE_CURVE(({weights})) REPRESENTATION_ITEM($));ENDSEC;",
            points[0], points[1], points[2]
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let part = crate::part21::parse(&ctx, text.as_bytes()).unwrap();
        let reader = Reader {
            part: &part,
            parameter_at: BTreeMap::new(),
            sketch_at: BTreeMap::new(),
            plane_at: BTreeMap::new(),
            axis_at: BTreeMap::new(),
            history: History::default(),
        };
        reader.arc(part.get(9).unwrap())
    }

    const QUARTER: &str = "1.,0.707106781186548,1.";

    #[test]
    fn an_arc_stored_clockwise_swaps_its_ends() {
        let (curve, clockwise) =
            arc_of(["4.,1.", "4.,0.", "3.,0."], QUARTER, "CIRCULAR_ARC", "3,3").unwrap();
        let Curve::Arc { start, end, .. } = curve else {
            panic!("arc");
        };
        assert!(clockwise);
        assert!((start[0] - 30.0).abs() < 1.0e-9 && (end[0] - 40.0).abs() < 1.0e-9);
    }

    #[test]
    fn a_curve_that_is_no_single_span_circular_arc_is_refused() {
        assert!(arc_of(["3.,0.", "4.,0.", "4.,1."], QUARTER, "UNSPECIFIED", "3,3").is_err());
        assert!(arc_of(
            ["3.,0.", "4.,0.", "4.,1."],
            "1.,0.9,1.",
            "CIRCULAR_ARC",
            "3,3"
        )
        .is_err());
        assert!(arc_of(
            ["3.,0.", "4.,0.", "4.,1."],
            "1.,1.,1.",
            "CIRCULAR_ARC",
            "3,3"
        )
        .is_err());
        assert!(arc_of(
            ["3.,0.", "4.,0.", "4.,1."],
            QUARTER,
            "CIRCULAR_ARC",
            "3,1,3"
        )
        .is_err());
        assert!(arc_of(["3.,0.", "4.,0.", "5.,0."], QUARTER, "CIRCULAR_ARC", "3,3").is_err());
    }

    fn read_states(states: &[(&str, i64)], broken: Option<usize>) -> History {
        let ids: Vec<String> = (0..states.len()).map(|n| format!("#{}", 100 + n)).collect();
        let mut lines = vec![
            "HEADER;".to_owned(),
            "FILE_SCHEMA (('ALIBRE_SCHEMA'));".to_owned(),
            "ENDSEC;".to_owned(),
            "DATA;".to_owned(),
            format!("#1=DESIGNPARTSTATECONTEXT(({}),#100);", ids.join(",")),
        ];
        for (n, (name, index)) in states.iter().enumerate() {
            let base = 200 + 10 * n;
            lines.push(format!(
                "#{}=DESIGNSTATE('{name}',{index},#{base},.T.,$,$,$,$,$);",
                100 + n
            ));
            lines.push(format!("#{base}=DESIGNPOINTOPERATION($,#{});", base + 1));
            lines.push(format!(
                "#{}=DESIGNPRIMARYPOINT($,'p',#{});",
                base + 1,
                base + 2
            ));
            if broken != Some(n) {
                lines.push(format!("#{}=CARTESIAN_POINT('',(0.,0.,0.));", base + 2));
            }
        }
        lines.push("ENDSEC;".to_owned());
        let text = lines.join("\n");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let part = crate::part21::parse(&ctx, text.as_bytes()).unwrap();
        read(&part).unwrap().unwrap()
    }

    fn charged_as(history: &History, code: AlibreLossCode) -> Vec<&LossNote> {
        history
            .losses
            .iter()
            .filter(|note| note.code == code.kind())
            .collect()
    }

    #[test]
    fn an_index_that_disagrees_with_the_position_is_charged_and_the_list_orders() {
        let history = read_states(&[("A", 0), ("B", 5), ("C", 0)], None);
        let names: Vec<_> = history.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["A", "B", "C"]);
        let notes = charged_as(&history, AlibreLossCode::HistoryStateIndexMismatch);
        let [note] = notes.as_slice() else {
            panic!("one loss");
        };
        assert_eq!(note.severity, Severity::Warning);
        assert!(note.message.starts_with("1 states"), "{}", note.message);
        assert!(note.message.contains("state B at position 1"));
    }

    #[test]
    fn an_unreadable_state_keeps_the_states_that_read() {
        let history = read_states(&[("A", 0), ("B", 0), ("C", 0)], Some(1));
        let names: Vec<_> = history.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["A", "C"]);
        assert_eq!(history.first_unread, Some(1));
        let notes = charged_as(&history, AlibreLossCode::HistoryStateUnread);
        let [note] = notes.as_slice() else {
            panic!("one loss");
        };
        assert_eq!(note.severity, Severity::Warning);
        assert!(note.message.contains("position 1"), "{}", note.message);
        assert!(charged_as(&history, AlibreLossCode::HistoryStateIndexMismatch).is_empty());
    }

    #[test]
    fn counterbore_reads_its_three_parameters() {
        let text = b"DATA;
#1=DESIGNSTATE('Hole',1,#2);
#2=HOLEOPERATION((),1,#10,#3);
#3=COUNTERBOREDHOLE((0,1,2),(#4,#5,#6),#7);
#4=DOUBLEPARAMETER('bore','','',$,$,0,$,$,$,$,$,0.5);
#5=DOUBLEPARAMETER('head','','',$,$,0,$,$,$,$,$,1.2);
#6=DOUBLEPARAMETER('depth','','',$,$,0,$,$,$,$,$,0.3);
#7=THROUGHALLENDCONDITION();
#8=DESIGNSTATE('Chamfer',2,#9);
#9=FILLETOPERATION((),(),$,(#4),(#6),.F.,.F.);
ENDSEC;";
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let part = crate::part21::parse(&ctx, text).unwrap();
        let mut reader = Reader {
            part: &part,
            parameter_at: BTreeMap::new(),
            sketch_at: BTreeMap::from([(10, 0)]),
            plane_at: BTreeMap::new(),
            axis_at: BTreeMap::new(),
            history: History::default(),
        };
        let (_, _, hole) = reader.state(1).unwrap();
        let Operation::Hole {
            diameter,
            head: Some((head, depth)),
            end: End::ThroughAll,
            ..
        } = hole.operation
        else {
            panic!("counterbore");
        };
        for (at, expected) in [(diameter, 5.0), (head, 12.0), (depth, 3.0)] {
            assert!((reader.history.parameters[at].value - expected).abs() < 1.0e-9);
        }
        let (_, _, fillet) = reader.state(8).unwrap();
        assert!(
            matches!(fillet.operation, Operation::Fillet { radius, end_radius, .. } if radius == diameter && end_radius == Some(depth))
        );
        assert_eq!(
            charged_as(&reader.history, AlibreLossCode::HistoryHoleShapeAssumed).len(),
            1
        );
    }

    #[test]
    fn fillet_and_chamfer_refuse_malformed_edge_and_radius_lists() {
        for (name, body, expected) in [
            (
                "fillet_non_signature_target",
                "#8=DESIGNSTATE('F',1,#9);
#9=FILLETOPERATION((),(#10),#4,$,$,.F.,.F.);
#10=OPERATIONTARGETPROXY($,#11,0,0,3,0);
#11=OTHERENTITY('#0');",
                "TOPOLOGYSIGNATURE",
            ),
            (
                "fillet_missing_signature_text",
                "#8=DESIGNSTATE('F',1,#9);
#9=FILLETOPERATION((),(#10),#4,$,$,.F.,.F.);
#10=OPERATIONTARGETPROXY($,#11,0,0,3,0);
#11=TOPOLOGYSIGNATURE($);",
                "no text",
            ),
            (
                "fillet_missing_edge_list",
                "#8=DESIGNSTATE('F',1,#9);
#9=FILLETOPERATION((),$,#4,$,$,.F.,.F.);",
                "no edge list",
            ),
            (
                "fillet_non_list_radius_slot",
                "#8=DESIGNSTATE('F',1,#9);
#9=FILLETOPERATION((),(),#4,5,$,.F.,.F.);",
                "radius list holds a non-reference",
            ),
            (
                "fillet_non_ref_in_radius_list",
                "#8=DESIGNSTATE('F',1,#9);
#9=FILLETOPERATION((),(),#4,(5),$,.F.,.F.);",
                "radius list holds a non-reference",
            ),
            (
                "chamfer_missing_edge_list",
                "#8=DESIGNSTATE('C',1,#9);
#9=CHAMFERDDOPERATION((),$,#4,$,$,.F.,.F.,0);",
                "no edge list",
            ),
        ] {
            let text = format!(
                "DATA;\n#4=DOUBLEPARAMETER('r','','',$,$,0,$,$,$,$,$,0.5);\n{body}\nENDSEC;"
            );
            let arena = DecodeArena::new();
            let policy = DecodePolicy::service();
            let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
            let part = crate::part21::parse(&ctx, text.as_bytes()).unwrap();
            let mut reader = Reader {
                part: &part,
                parameter_at: BTreeMap::new(),
                sketch_at: BTreeMap::new(),
                plane_at: BTreeMap::new(),
                axis_at: BTreeMap::new(),
                history: History::default(),
            };
            let error = reader.state(8).unwrap_err();
            assert!(
                error.to_string().contains(expected),
                "{name}: unexpected error {error}"
            );
        }
    }

    fn read_text(data: &str) -> History {
        let text =
            format!("HEADER;\nFILE_SCHEMA (('ALIBRE_SCHEMA'));\nENDSEC;\nDATA;\n{data}\nENDSEC;");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let part = crate::part21::parse(&ctx, text.as_bytes()).unwrap();
        read(&part).unwrap().unwrap()
    }

    #[test]
    fn a_state_that_does_not_read_leaves_no_parameter_and_no_loss_of_its_own() {
        let history = read_text(
            "#1=DESIGNPARTSTATECONTEXT((#8),#8);
#4=DOUBLEPARAMETER('r','','',$,$,99,$,$,$,$,$,0.5);
#8=DESIGNSTATE('C',1,#9);
#9=CHAMFERDDOPERATION((),$,#4,$,$,.F.,.F.,0);",
        );
        assert!(history.features.is_empty());
        assert!(history.parameters.is_empty());
        let codes: Vec<_> = history
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect();
        assert_eq!(codes, [AlibreLossCode::HistoryStateUnread.kind()]);
    }

    #[test]
    fn a_parameter_that_does_not_read_loses_itself_and_keeps_its_table() {
        let history = read_text(
            "#1=DESIGNPARTSTATECONTEXT((),$);
#2=PARAMETERTABLE((#3,#4,#5));
#3=DOUBLEPARAMETER('a','','',$,$,0,$,$,$,$,$,0.5);
#4=DOUBLEPARAMETER('b','','',$,$,0,$,$,$,$,$,$);
#5=DOUBLEPARAMETER('c','','',$,$,0,$,$,$,$,$,0.7);",
        );
        let names: Vec<_> = history
            .parameters
            .iter()
            .map(|parameter| parameter.name.as_str())
            .collect();
        assert_eq!(names, ["a", "c"]);
        let notes = charged_as(&history, AlibreLossCode::HistoryRecordUnread);
        let [note] = notes.as_slice() else {
            panic!("one loss: {:?}", history.losses);
        };
        assert!(note.message.contains("#4"), "{}", note.message);
    }

    #[test]
    fn an_extrusion_reads_a_through_all_end_and_charges_its_assumed_direction() {
        for (condition, reversed, assumed) in [
            ("THROUGHALLENDCONDITION(0,0,.F.)", false, 1),
            ("THROUGHALLENDCONDITION(0,0,.T.)", true, 1),
            ("THROUGHALLENDCONDITION()", false, 1),
            ("BLINDENDCONDITION(0,0,.T.,#4)", true, 0),
        ] {
            let text = format!(
                "DATA;
#1=DESIGNSTATE('E',1,#2);
#2=EXTRUDESKETCHOPERATION((),1,#10,#3,$,$,$,2,$,.F.);
#3={condition};
#4=DOUBLEPARAMETER('d','','',$,$,0,$,$,$,$,$,0.5);
ENDSEC;"
            );
            let arena = DecodeArena::new();
            let policy = DecodePolicy::service();
            let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
            let part = crate::part21::parse(&ctx, text.as_bytes()).unwrap();
            let mut reader = Reader {
                part: &part,
                parameter_at: BTreeMap::new(),
                sketch_at: BTreeMap::from([(10, 0)]),
                plane_at: BTreeMap::new(),
                axis_at: BTreeMap::new(),
                history: History::default(),
            };
            let (_, _, feature) = reader.state(1).unwrap();
            let end = if assumed == 1 {
                End::ThroughAll
            } else {
                End::Blind(0)
            };
            assert_eq!(
                feature.operation,
                Operation::Extrude {
                    cut: Some(true),
                    sketch: 0,
                    end,
                    reversed,
                },
                "{condition}"
            );
            assert_eq!(
                charged_as(&reader.history, AlibreLossCode::HistoryDirectionFlagAssumed).len(),
                assumed,
                "{condition}"
            );
        }
    }

    #[test]
    fn parameter_table_refuses_malformed_list() {
        let text = b"HEADER;
FILE_SCHEMA (('ALIBRE_SCHEMA'));
ENDSEC;
DATA;
#1=DESIGNPARTSTATECONTEXT((),$);
#2=PARAMETERTABLE((42));
ENDSEC;";
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let part = crate::part21::parse(&ctx, text).unwrap();
        let error = read(&part).unwrap_err();
        assert!(
            error.to_string().contains("PARAMETERTABLE"),
            "unexpected error {error}"
        );
    }

    #[test]
    fn malformed_dimension_list_reports_loss_instead_of_dropping() {
        let text = b"DATA;
#1=EXTRUDESKETCHOPERATION(42,0,#2,#3,$,$,$,2,$,.F.);
ENDSEC;";
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let part = crate::part21::parse(&ctx, text).unwrap();
        let mut reader = Reader {
            part: &part,
            parameter_at: BTreeMap::new(),
            sketch_at: BTreeMap::new(),
            plane_at: BTreeMap::new(),
            axis_at: BTreeMap::new(),
            history: History::default(),
        };
        reader.dimension_annotations(part.get(1).unwrap(), "E1", None);
        let notes = charged_as(
            &reader.history,
            AlibreLossCode::HistoryDimensionAnnotationUnmapped,
        );
        assert_eq!(notes.len(), 1);
        assert!(
            notes[0].message.contains("is not a list"),
            "{}",
            notes[0].message
        );
    }
}

#[cfg(test)]
mod body_form_tests {
    use super::*;

    #[test]
    fn an_unread_thickness_parameter_prevents_solid_output() {
        for (name, args) in [
            (
                "EXTRUDESKETCHOPERATION",
                vec![
                    Value::List(vec![]),
                    Value::Int(0),
                    Value::Ref(2),
                    Value::Ref(3),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Int(2),
                    Value::Null,
                    Value::Enum("F".into()),
                ],
            ),
            (
                "REVOLVESKETCHOPERATION",
                vec![
                    Value::List(vec![]),
                    Value::Int(0),
                    Value::Ref(2),
                    Value::Ref(3),
                    Value::Null,
                    Value::Null,
                    Value::Int(2),
                    Value::Ref(7),
                    Value::Ref(8),
                    Value::Enum("F".into()),
                ],
            ),
            (
                "SWEEPSKETCHOPERATION",
                vec![
                    Value::List(vec![]),
                    Value::Int(0),
                    Value::Ref(2),
                    Value::List(vec![Value::Ref(3)]),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Enum("F".into()),
                    Value::Int(2),
                    Value::Ref(9),
                    Value::Enum("F".into()),
                ],
            ),
        ] {
            let mut part = Part21::default();
            for (id, class) in [(9, "SWEEPENTIREPATHCONDITION"), (10, "DOUBLEPARAMETER")] {
                part.instances.insert(
                    id,
                    Instance {
                        id,
                        name: class.into(),
                        args: vec![],
                        parts: vec![],
                    },
                );
            }
            let mut operation = Instance {
                id: 1,
                name: name.into(),
                args,
                parts: vec![],
            };
            assert!(solid_output_shape(&operation, &part));
            operation.args[1] = Value::Int(1);
            assert_eq!(
                solid_output_shape(&operation, &part),
                name == "EXTRUDESKETCHOPERATION"
            );
            operation.args[1] = Value::Int(2);
            assert!(!solid_output_shape(&operation, &part));
            operation.args[1] = Value::Int(0);
            operation.args[4] = Value::Ref(10);
            assert!(!solid_output_shape(&operation, &part));
            operation.args[4] = Value::Null;
            operation.args.push(Value::Null);
            assert!(!solid_output_shape(&operation, &part));
        }
    }
}
