// SPDX-License-Identifier: Apache-2.0
//! The schema properties that hold operands of a record (spec §19.3).
//!
//! The writer takes each operand that a row names out of the record, and the
//! reader puts it back, so an operand has one form.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::num::NonZeroI8;

use cadmpeg_core::json;
use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
use serde_json::{Map, Value};

/// The applied schema of the formula of a parameter.
pub(crate) const EXPRESSION_API: &str = "CadmpegExpressionAPI:value";

/// The applied schema of the identity of a record in its source system. An
/// instance has the name of the system.
pub(crate) const SOURCE_ID_API: &str = "CadmpegSourceIdAPI";

/// The namespace of the properties of [`SOURCE_ID_API`].
pub(crate) const SOURCE_ID: &str = "cadmpeg:sourceId";

/// The start of the source attribute that states the design format of a
/// system. The name of the system follows.
pub(crate) const DESIGN_FORMAT: &str = "design_format.";

/// The instance name of [`SOURCE_ID_API`] for the system `system`.
pub(crate) fn source_instance(system: &str) -> String {
    let mut name: String = system
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        name.insert(0, '_');
    }
    name
}

/// The form of an operand in the record and in its property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// One of the tokens the schema allows.
    Token(&'static [&'static str]),
    Text,
    /// A literal or the value of a parameter: millimetres in the record, and
    /// layer units in the property.
    LengthDimension,
    /// Radians in the record, and degrees in the property.
    AngleDimension,
    RatioDimension,
    CountDimension,
    BooleanDimension,
    Point,
    Direction,
}

/// One operand: its path in the record, its property, and the applied schema
/// of the property. `#` in the names stands for the index that `#` in the
/// path takes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Row {
    pub(crate) schema: &'static str,
    pub(crate) property: &'static str,
    pub(crate) path: &'static str,
    pub(crate) form: Form,
    /// The path and the text that select this row.
    pub(crate) when: Option<(&'static str, &'static str)>,
}

const fn row(schema: &'static str, property: &'static str, path: &'static str, form: Form) -> Row {
    Row {
        schema,
        property,
        path,
        form,
        when: None,
    }
}

const fn when(row: Row, path: &'static str, text: &'static str) -> Row {
    Row {
        when: Some((path, text)),
        ..row
    }
}

/// The operands of a feature, in its record.
pub(crate) const OPERATION: &str = "definition/operation/value";
/// The member that holds them in the encoded record.
pub(crate) const ENCODED_OPERATION: &str = "operation";

/// The number that a property holds, and the parameter that drives it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Operand {
    Token(String),
    Text(String),
    Real(f64),
    Count(i64),
    Bool(bool),
    /// The identity of the parameter that drives the property.
    Driven(String),
    Point([f64; 3]),
    Direction([f64; 3]),
}

const LIMITS: &[&str] = &[
    "atOrigin",
    "amount",
    "throughAll",
    "next",
    "last",
    "toGeometry",
    "toPlane",
    "toPoint",
    "native",
    "unread",
];

macro_rules! limits {
    ($form:expr) => {
        [
            row(
                "CadmpegLimitAPI:start",
                "cadmpeg:limit:start:type",
                "span/start/kind",
                Form::Token(LIMITS),
            ),
            row(
                "CadmpegLimitAPI:start",
                "cadmpeg:limit:start:amount",
                "span/start/value",
                $form,
            ),
            when(
                row(
                    "CadmpegLimitAPI:end",
                    "cadmpeg:limit:end:type",
                    "span/end/kind",
                    Form::Token(LIMITS),
                ),
                "span/kind",
                "between",
            ),
            when(
                row(
                    "CadmpegLimitAPI:end",
                    "cadmpeg:limit:end:amount",
                    "span/end/value",
                    $form,
                ),
                "span/kind",
                "between",
            ),
            when(
                row(
                    "CadmpegLimitAPI:end",
                    "cadmpeg:limit:end:amount",
                    "span/amount",
                    $form,
                ),
                "span/kind",
                "symmetric",
            ),
        ]
    };
}

const RESULT: [Row; 3] = [
    row(
        "CadmpegResultAPI",
        "cadmpeg:result:bodyType",
        "output/body/kind",
        Form::Token(&["solid", "thin", "sheet"]),
    ),
    row(
        "CadmpegResultAPI",
        "cadmpeg:result:boolean",
        "output/boolean/kind",
        Form::Token(&["newBody"]),
    ),
    when(
        row(
            "CadmpegResultAPI",
            "cadmpeg:result:boolean",
            "output/boolean/op/kind",
            Form::Token(&[
                "join",
                "cut",
                "intersect",
                "assemble",
                "sew",
                "compound",
                "native",
            ]),
        ),
        "output/boolean/kind",
        "apply",
    ),
];

const EXTRUDE: [Row; 3] = [
    row(
        "CadmpegExtrudeAPI",
        "cadmpeg:extrude:directionType",
        "direction/kind",
        Form::Token(&["profileNormal", "along"]),
    ),
    when(
        row(
            "CadmpegExtrudeAPI",
            "cadmpeg:extrude:direction",
            "direction/direction/resolved",
            Form::Direction,
        ),
        "direction/kind",
        "along",
    ),
    row(
        "CadmpegExtrudeAPI",
        "cadmpeg:extrude:symmetry",
        "span/measure",
        Form::Token(&["perSide", "total"]),
    ),
];

const REVOLVE: [Row; 3] = [
    row(
        "CadmpegRevolveAPI",
        "cadmpeg:revolve:axisOrigin",
        "axis/resolved/origin",
        Form::Point,
    ),
    row(
        "CadmpegRevolveAPI",
        "cadmpeg:revolve:axisDirection",
        "axis/resolved/direction",
        Form::Direction,
    ),
    row(
        "CadmpegRevolveAPI",
        "cadmpeg:revolve:symmetry",
        "span/measure",
        Form::Token(&["perSide", "total"]),
    ),
];

macro_rules! conic {
    ($kind:literal) => {
        when(
            row(
                "CadmpegFilletAPI:set#",
                "cadmpeg:fillet:set#:conicRho",
                "sets/#/section/profile/value/value/rho",
                Form::RatioDimension,
            ),
            "sets/#/section/profile/value/kind",
            $kind,
        )
    };
}

const FILLET: [Row; 9] = [
    row(
        "CadmpegFilletAPI:set#",
        "cadmpeg:fillet:set#:selectionType",
        "sets/#/kind",
        Form::Token(&["edges", "faces", "fullRound"]),
    ),
    row(
        "CadmpegFilletAPI:set#",
        "cadmpeg:fillet:set#:sizeType",
        "sets/#/section/size/kind",
        Form::Token(&[
            "radius",
            "chord",
            "offsets",
            "variable",
            "held",
            "byProfile",
            "native",
        ]),
    ),
    when(
        row(
            "CadmpegFilletAPI:set#",
            "cadmpeg:fillet:set#:radius",
            "sets/#/section/size/value",
            Form::LengthDimension,
        ),
        "sets/#/section/size/kind",
        "radius",
    ),
    when(
        row(
            "CadmpegFilletAPI:set#",
            "cadmpeg:fillet:set#:radius",
            "sets/#/section/size/value",
            Form::LengthDimension,
        ),
        "sets/#/section/size/kind",
        "chord",
    ),
    when(
        row(
            "CadmpegFilletAPI:set#",
            "cadmpeg:fillet:set#:radius",
            "sets/#/section/size/value/first",
            Form::LengthDimension,
        ),
        "sets/#/section/size/kind",
        "offsets",
    ),
    when(
        row(
            "CadmpegFilletAPI:set#",
            "cadmpeg:fillet:set#:secondOffset",
            "sets/#/section/size/value/second",
            Form::LengthDimension,
        ),
        "sets/#/section/size/kind",
        "offsets",
    ),
    row(
        "CadmpegFilletAPI:set#",
        "cadmpeg:fillet:set#:profile",
        "sets/#/section/profile/kind",
        Form::Token(&["circular", "conic", "curvatureContinuous", "native"]),
    ),
    conic!("rho"),
    conic!("center_and_rho"),
];

macro_rules! chamfer {
    ($property:literal, $path:literal, $form:expr, $kind:literal) => {
        when(
            row(
                "CadmpegChamferAPI:set#",
                concat!("cadmpeg:chamfer:set#:", $property),
                concat!("sets/#/size/value", $path),
                $form,
            ),
            "sets/#/size/kind",
            $kind,
        )
    };
}

const CHAMFER: [Row; 13] = [
    row(
        "CadmpegChamferAPI:set#",
        "cadmpeg:chamfer:set#:sizeType",
        "sets/#/size/kind",
        Form::Token(&[
            "distance",
            "distances",
            "distanceAngle",
            "widthAngle",
            "heightAngle",
            "vertex",
            "native",
        ]),
    ),
    chamfer!("distance", "", Form::LengthDimension, "distance"),
    chamfer!("distance", "/first", Form::LengthDimension, "distances"),
    chamfer!(
        "secondDistance",
        "/second",
        Form::LengthDimension,
        "distances"
    ),
    chamfer!(
        "distance",
        "/distance",
        Form::LengthDimension,
        "distance_angle"
    ),
    chamfer!("angle", "/angle", Form::AngleDimension, "distance_angle"),
    chamfer!("distance", "/width", Form::LengthDimension, "width_angle"),
    chamfer!("angle", "/angle", Form::AngleDimension, "width_angle"),
    chamfer!("distance", "/height", Form::LengthDimension, "height_angle"),
    chamfer!("angle", "/angle", Form::AngleDimension, "height_angle"),
    chamfer!("distance", "/0/distance", Form::LengthDimension, "vertex"),
    chamfer!(
        "secondDistance",
        "/1/distance",
        Form::LengthDimension,
        "vertex"
    ),
    chamfer!(
        "thirdDistance",
        "/2/distance",
        Form::LengthDimension,
        "vertex"
    ),
];

const HOLE: [Row; 11] = [
    row(
        "CadmpegHoleAPI",
        "cadmpeg:hole:headType",
        "shape/head/kind",
        Form::Token(&[
            "plain",
            "counterbore",
            "countersink",
            "counterdrill",
            "spotface",
            "native",
        ]),
    ),
    row(
        "CadmpegHoleAPI",
        "cadmpeg:hole:diameter",
        "shape/diameter",
        Form::LengthDimension,
    ),
    row(
        "CadmpegHoleAPI",
        "cadmpeg:hole:headDiameter",
        "shape/head/value/diameter",
        Form::LengthDimension,
    ),
    row(
        "CadmpegHoleAPI",
        "cadmpeg:hole:headDepth",
        "shape/head/value/depth",
        Form::LengthDimension,
    ),
    row(
        "CadmpegHoleAPI",
        "cadmpeg:hole:headAngle",
        "shape/head/value/angle",
        Form::AngleDimension,
    ),
    row(
        "CadmpegHoleAPI",
        "cadmpeg:hole:bottomType",
        "shape/bottom/kind",
        Form::Token(&["flat", "drillPoint", "trimmed", "native"]),
    ),
    row(
        "CadmpegHoleAPI",
        "cadmpeg:hole:drillPointAngle",
        "shape/bottom/value/angle",
        Form::AngleDimension,
    ),
    row(
        "CadmpegHoleAPI",
        "cadmpeg:hole:depthTo",
        "shape/bottom/value/depth_to",
        Form::Token(&["shoulder", "tip"]),
    ),
    row(
        "CadmpegLimitAPI:end",
        "cadmpeg:limit:end:type",
        "extent/kind",
        Form::Token(LIMITS),
    ),
    row(
        "CadmpegLimitAPI:end",
        "cadmpeg:limit:end:amount",
        "extent/value",
        Form::LengthDimension,
    ),
    row(
        "CadmpegHoleAPI",
        "cadmpeg:hole:standardSize",
        "standard/size/value",
        Form::Text,
    ),
];

const DRAFT: [Row; 1] = [row(
    "CadmpegDraftAPI",
    "cadmpeg:draft:pullDirection",
    "pull/resolved",
    Form::Direction,
)];

const PRIMITIVE: [Row; 11] = [
    row(
        "CadmpegPrimitiveAPI",
        "cadmpeg:primitive:shape",
        "shape/kind",
        Form::Token(&[
            "box",
            "cylinder",
            "cone",
            "sphere",
            "torus",
            "ellipsoid",
            "prism",
            "wedge",
            "plane",
            "native",
        ]),
    ),
    row(
        "CadmpegPrimitiveAPI",
        "cadmpeg:primitive:origin",
        "placement/resolved/origin",
        Form::Point,
    ),
    row(
        "CadmpegPrimitiveAPI",
        "cadmpeg:primitive:xAxis",
        "placement/resolved/x_axis",
        Form::Direction,
    ),
    row(
        "CadmpegPrimitiveAPI",
        "cadmpeg:primitive:zAxis",
        "placement/resolved/z_axis",
        Form::Direction,
    ),
    when(
        row(
            "CadmpegPrimitiveAPI",
            "cadmpeg:primitive:sizeX",
            "shape/value/size/0",
            Form::LengthDimension,
        ),
        "shape/kind",
        "box",
    ),
    when(
        row(
            "CadmpegPrimitiveAPI",
            "cadmpeg:primitive:sizeY",
            "shape/value/size/1",
            Form::LengthDimension,
        ),
        "shape/kind",
        "box",
    ),
    when(
        row(
            "CadmpegPrimitiveAPI",
            "cadmpeg:primitive:sizeZ",
            "shape/value/size/2",
            Form::LengthDimension,
        ),
        "shape/kind",
        "box",
    ),
    when(
        row(
            "CadmpegPrimitiveAPI",
            "cadmpeg:primitive:sizeZ",
            "shape/value/height",
            Form::LengthDimension,
        ),
        "shape/kind",
        "cylinder",
    ),
    when(
        row(
            "CadmpegPrimitiveAPI",
            "cadmpeg:primitive:radius",
            "shape/value/radius/value",
            Form::LengthDimension,
        ),
        "shape/value/radius/kind",
        "radius",
    ),
    when(
        row(
            "CadmpegPrimitiveAPI",
            "cadmpeg:primitive:radius",
            "shape/value/radii/0/value",
            Form::LengthDimension,
        ),
        "shape/value/radii/0/kind",
        "radius",
    ),
    when(
        row(
            "CadmpegPrimitiveAPI",
            "cadmpeg:primitive:secondRadius",
            "shape/value/radii/1/value",
            Form::LengthDimension,
        ),
        "shape/value/radii/1/kind",
        "radius",
    ),
];

macro_rules! run {
    ($name:literal, $path:literal, $span:expr) => {
        [
            row(
                concat!("CadmpegPatternAPI:", $name),
                concat!("cadmpeg:pattern:", $name, ":spacingType"),
                concat!("layout/value/", $path, "/spacing/kind"),
                Form::Token(&[
                    "pitch",
                    "span",
                    "pitchSpan",
                    "fit",
                    "upTo",
                    "list",
                    "native",
                ]),
            ),
            row(
                concat!("CadmpegPatternAPI:", $name),
                concat!("cadmpeg:pattern:", $name, ":count"),
                concat!("layout/value/", $path, "/spacing/value/count"),
                Form::CountDimension,
            ),
            row(
                concat!("CadmpegPatternAPI:", $name),
                concat!("cadmpeg:pattern:", $name, ":spacing"),
                concat!("layout/value/", $path, "/spacing/value/pitch"),
                $span,
            ),
            row(
                concat!("CadmpegPatternAPI:", $name),
                concat!("cadmpeg:pattern:", $name, ":span"),
                concat!("layout/value/", $path, "/spacing/value/span"),
                $span,
            ),
        ]
    };
}

const LAYOUT: [Row; 1] = [row(
    "CadmpegPatternAPI:first",
    "cadmpeg:pattern:first:layout",
    "layout/kind",
    Form::Token(&[
        "linear", "circular", "path", "points", "table", "mirror", "scale", "follow", "native",
    ]),
)];
const LINEAR: [Row; 2] = [
    row(
        "CadmpegPatternAPI:first",
        "cadmpeg:pattern:first:direction",
        "layout/value/first/direction/resolved",
        Form::Direction,
    ),
    row(
        "CadmpegPatternAPI:second",
        "cadmpeg:pattern:second:direction",
        "layout/value/second/direction/resolved",
        Form::Direction,
    ),
];
const CIRCULAR: [Row; 2] = [
    row(
        "CadmpegPatternAPI:first",
        "cadmpeg:pattern:first:origin",
        "layout/value/axis/resolved/origin",
        Form::Point,
    ),
    row(
        "CadmpegPatternAPI:first",
        "cadmpeg:pattern:first:direction",
        "layout/value/axis/resolved/direction",
        Form::Direction,
    ),
];
const MIRROR: [Row; 2] = [
    row(
        "CadmpegPatternAPI:first",
        "cadmpeg:pattern:first:origin",
        "layout/value/plane/resolved/origin",
        Form::Point,
    ),
    row(
        "CadmpegPatternAPI:first",
        "cadmpeg:pattern:first:direction",
        "layout/value/plane/resolved/normal",
        Form::Direction,
    ),
];

const DATUM_TYPE: [Row; 1] = [row(
    "CadmpegDatumAPI",
    "cadmpeg:datum:type",
    "element/kind",
    Form::Token(&["points", "axis", "plane", "frame"]),
)];
const DATUM_ORIGIN: [Row; 1] = [row(
    "CadmpegDatumAPI",
    "cadmpeg:datum:origin",
    "element/value/resolved/origin",
    Form::Point,
)];
const DATUM_AXIS: [Row; 1] = [row(
    "CadmpegDatumAPI",
    "cadmpeg:datum:zAxis",
    "element/value/resolved/direction",
    Form::Direction,
)];
const DATUM_PLANE: [Row; 2] = [
    row(
        "CadmpegDatumAPI",
        "cadmpeg:datum:xAxis",
        "element/value/resolved/x_axis",
        Form::Direction,
    ),
    row(
        "CadmpegDatumAPI",
        "cadmpeg:datum:zAxis",
        "element/value/resolved/normal",
        Form::Direction,
    ),
];
const DATUM_FRAME: [Row; 2] = [
    row(
        "CadmpegDatumAPI",
        "cadmpeg:datum:xAxis",
        "element/value/resolved/x_axis",
        Form::Direction,
    ),
    row(
        "CadmpegDatumAPI",
        "cadmpeg:datum:zAxis",
        "element/value/resolved/z_axis",
        Form::Direction,
    ),
];

const LENGTH_LIMITS: [Row; 5] = limits!(Form::LengthDimension);
const ANGLE_LIMITS: [Row; 5] = limits!(Form::AngleDimension);
const FIRST_RUN: [Row; 4] = run!("first", "first/run", Form::LengthDimension);
const SECOND_RUN: [Row; 4] = run!("second", "second/run", Form::LengthDimension);
const ANGULAR_RUN: [Row; 4] = run!("first", "angular", Form::AngleDimension);

/// The canonical unit of a quantity of `exponents` of length, mass, angle,
/// and time.
fn canonical_unit(exponents: [i32; 4]) -> Option<Unit> {
    const SYMBOLS: [UnitSymbol; 4] = [
        UnitSymbol::Mm,
        UnitSymbol::Kg,
        UnitSymbol::Rad,
        UnitSymbol::S,
    ];
    let factors = SYMBOLS
        .into_iter()
        .zip(exponents)
        .filter(|(_, exponent)| *exponent != 0)
        .map(|(symbol, exponent)| {
            let power = NonZeroI8::new(i8::try_from(exponent).ok()?)?;
            Some(UnitFactor { symbol, power })
        });
    factors.collect::<Option<Vec<_>>>().map(Unit)
}

/// Defines the parameter `record`, which states a value and no definition, by
/// a literal of that value.
pub(crate) fn put_literal_definition(record: &mut Value) -> Result<(), String> {
    let literal: Node<ParameterRef> = match at(record, "value/value") {
        None => {
            put(record, "definition/kind", json!("unset"));
            return Ok(());
        }
        Some(Value::Bool(value)) => Node::Boolean(*value),
        Some(Value::String(text)) => Node::Text(text.clone()),
        Some(value) => {
            let unit = canonical_unit(super::exponents(record).unwrap_or_default())
                .ok_or("the dimension of the parameter has an exponent out of range")?;
            value
                .as_f64()
                .and_then(|value| Node::literal(value, unit))
                .ok_or("the value of the parameter has no literal")?
        }
    };
    let definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(literal)));
    let definition = cadmpeg_core::serde_erase::json::to_value(&definition)
        .map_err(|error| error.to_string())?;
    put(record, "definition", definition);
    Ok(())
}

/// The unit of a quantity of `exponents` that `symbol` names.
pub(crate) fn display_unit(symbol: &str, exponents: [i32; 4]) -> Option<Value> {
    let named: UnitSymbol =
        cadmpeg_core::serde_erase::json::from_value(Value::from(symbol)).ok()?;
    let unit = Unit::from(named);
    let (_, of) = unit.canonical()?;
    let same = [of.length, of.mass, of.angle, of.time].map(i32::from) == exponents;
    same.then(|| cadmpeg_core::serde_erase::json::to_value(&unit).ok())?
}

/// The symbol of the unit `value` of one symbol to the first power.
pub(crate) fn unit_symbol(value: &Value) -> Option<String> {
    let unit: Unit = cadmpeg_core::serde_erase::json::from_value(value.clone()).ok()?;
    let symbol = cadmpeg_core::serde_erase::json::to_value(unit.symbol()?).ok()?;
    symbol.as_str().map(str::to_owned)
}

/// Whether the reader takes the properties of the applied schema `schema` of a
/// design prim.
pub(crate) fn reads_schema(schema: &str) -> bool {
    const GROUPS: &[&[Row]] = &[
        &LENGTH_LIMITS,
        &RESULT,
        &EXTRUDE,
        &REVOLVE,
        &FILLET,
        &CHAMFER,
        &HOLE,
        &DRAFT,
        &PRIMITIVE,
        &LAYOUT,
        &DATUM_TYPE,
    ];
    let name = |schema: &'_ str| schema.split(':').next().unwrap_or_default().to_owned();
    schema == EXPRESSION_API
        || name(schema) == SOURCE_ID_API
        || GROUPS
            .iter()
            .copied()
            .flatten()
            .any(|row| name(row.schema) == name(schema))
}

/// The members of the record of `operation` that a record may leave unstated
/// and that [`complete`] supplies.
fn supplied(operation: &str) -> &'static [&'static str] {
    match operation {
        "extrude" => &["direction", "origin", "span"],
        _ => &[],
    }
}

/// Puts a null into the record `value` of `operation` at each member that
/// [`complete`] would supply and that the record leaves unstated.
pub(crate) fn mark_unstated(operation: &str, value: &mut Value) {
    for member in supplied(operation) {
        if at(value, member).is_none() {
            put(value, member, Value::Null);
        }
    }
}

/// Puts into the record `value` of `operation` the members that a stage may
/// leave out, each with the meaning of its absence (spec §19.2).
pub(crate) fn complete(operation: &str, sets: usize, value: &mut Value) {
    let literal = |value: bool| json!({ "kind": "literal", "value": value });
    let mut members: Vec<(&str, Value)> = match operation {
        "extrude" => vec![
            ("direction/kind", json!("profile_normal")),
            ("direction/reversed", literal(false)),
            ("origin/kind", json!("profile_plane")),
            ("span/kind", json!("between")),
        ],
        "fillet" => vec![
            ("sets", (0..sets).map(|_| json!({})).collect()),
            ("controls/corners", json!([])),
            ("controls/limits", json!([])),
            ("controls/transitions", json!([])),
        ],
        _ => return,
    };
    members.push(("native_options", json!({})));
    members.push(("source_settings", json!({})));
    for (path, member) in members {
        let unstated = path
            .split('/')
            .next()
            .and_then(|first| at(value, first))
            .is_some_and(Value::is_null);
        if !unstated && at(value, path).is_none() {
            put(value, path, member);
        }
    }
    for member in supplied(operation) {
        if at(value, member).is_some_and(Value::is_null) {
            take(value, member);
        }
    }
}

/// Puts into each fillet set the members that its other members imply: the
/// hold lines of a set that rounds edges, and the sizing of its profile.
pub(crate) fn complete_sets(operation: &str, value: &mut Value) {
    if operation != "fillet" {
        return;
    }
    let sets = value.get_mut("sets").and_then(Value::as_array_mut);
    for set in sets.into_iter().flatten() {
        if at(set, "kind").and_then(Value::as_str) == Some("edges") && at(set, "hold").is_none() {
            put(set, "hold", json!([null, null]));
        }
        if at(set, "section/profile/value").is_none() {
            let implied = match at(set, "section/profile/kind").and_then(Value::as_str) {
                Some("conic") => json!({ "kind": "rho", "value": {} }),
                Some("curvature_continuous") => json!({}),
                _ => continue,
            };
            put(set, "section/profile/value", implied);
        }
    }
}

/// Puts into fillet set `index` the radii in millimetres at the fractions
/// `stations` of its edge chain, where the record states no stations.
pub(crate) fn put_stations(
    value: &mut Value,
    index: usize,
    stations: &[f64],
    radii: &[f64],
) -> bool {
    let size = format!("sets/{index}/section/size");
    let variable = at(value, &format!("{size}/kind")).and_then(Value::as_str) == Some("variable");
    let points = format!("{size}/value/points");
    if !variable || stations.len() != radii.len() || at(value, &points).is_some() {
        return false;
    }
    let literal = |value: f64| json!({ "kind": "literal", "value": value });
    let stated = stations
        .iter()
        .zip(radii)
        .map(|(station, radius)| {
            let place = json!({ "along": { "kind": "chain" }, "fraction": literal(*station) });
            json!({
                "at": { "kind": "parameter", "value": place },
                "value": literal(*radius),
            })
        })
        .collect();
    put(value, &points, stated)
}

/// The rows of `operation`, whose record is `value`.
pub(crate) fn rows(operation: &str, value: &Value) -> Vec<&'static Row> {
    let kind = |path: &str| at(value, path).and_then(Value::as_str).unwrap_or_default();
    let groups: &[&'static [Row]] = match operation {
        "extrude" => &[&EXTRUDE, &LENGTH_LIMITS, &RESULT],
        "revolve" => &[&REVOLVE, &ANGLE_LIMITS, &RESULT],
        "sweep" | "loft" | "helical_sweep" => &[&RESULT],
        "fillet" => &[&FILLET],
        "chamfer" => &[&CHAMFER],
        "hole" => &[&HOLE],
        "draft" => &[&DRAFT],
        "primitive" => &[&PRIMITIVE, &RESULT],
        "pattern" => match kind("layout/kind") {
            "linear" => &[&LAYOUT, &LINEAR, &FIRST_RUN, &SECOND_RUN],
            "circular" => &[&LAYOUT, &CIRCULAR, &ANGULAR_RUN],
            "mirror" => &[&LAYOUT, &MIRROR],
            _ => &[&LAYOUT],
        },
        "datum" => match kind("element/kind") {
            "axis" => &[&DATUM_TYPE, &DATUM_ORIGIN, &DATUM_AXIS],
            "plane" => &[&DATUM_TYPE, &DATUM_ORIGIN, &DATUM_PLANE],
            "frame" => &[&DATUM_TYPE, &DATUM_ORIGIN, &DATUM_FRAME],
            _ => &[&DATUM_TYPE],
        },
        _ => &[],
    };
    groups.iter().copied().flatten().collect()
}

/// The row of the kind that selects the other rows of `operation`.
pub(crate) const fn selector(operation: &str) -> Option<&'static Row> {
    match operation.as_bytes() {
        b"pattern" => Some(&LAYOUT[0]),
        b"datum" => Some(&DATUM_TYPE[0]),
        _ => None,
    }
}

pub(crate) fn at<'v>(value: &'v Value, path: &str) -> Option<&'v Value> {
    path.split('/').try_fold(value, |held, part| match held {
        Value::Object(fields) => fields.get(part),
        Value::Array(items) => items.get(part.parse::<usize>().ok()?),
        _ => None,
    })
}

/// Takes the value at `path` out of `value`, with each structure that is
/// empty without it. An array keeps the place.
pub(crate) fn take(value: &mut Value, path: &str) -> Option<Value> {
    match path.split_once('/') {
        None => match value {
            Value::Object(fields) => fields.remove(path),
            Value::Array(items) => items.get_mut(path.parse::<usize>().ok()?).map(Value::take),
            _ => None,
        },
        Some((part, rest)) => match value {
            Value::Object(fields) => {
                let held = fields.get_mut(part)?;
                let taken = take(held, rest)?;
                if held.as_object().is_some_and(Map::is_empty) {
                    fields.remove(part);
                }
                Some(taken)
            }
            Value::Array(items) => take(items.get_mut(part.parse::<usize>().ok()?)?, rest),
            _ => None,
        },
    }
}

/// Puts `operand` at `path`, with each structure that the path needs.
pub(crate) fn put(value: &mut Value, path: &str, operand: Value) -> bool {
    let mut held = value;
    for part in path.split('/') {
        if held.is_null() {
            *held = Value::Object(Map::new());
        }
        held = match held {
            Value::Object(fields) => fields.entry(part).or_insert(Value::Null),
            Value::Array(items) => {
                let Some(item) = part
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| items.get_mut(index))
                else {
                    return false;
                };
                item
            }
            _ => return false,
        };
    }
    *held = operand;
    true
}

pub(crate) fn camel(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut upper = false;
    for character in text.chars() {
        if character == '_' {
            upper = true;
        } else if upper {
            out.push(character.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(character);
        }
    }
    out
}

pub(crate) fn snake(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(character.to_ascii_lowercase());
    }
    out
}

pub(crate) fn triple(value: &Value) -> Option<[f64; 3]> {
    let fields = value.as_object().filter(|fields| fields.len() == 3)?;
    Some([
        fields.get("x")?.as_f64()?,
        fields.get("y")?.as_f64()?,
        fields.get("z")?.as_f64()?,
    ])
}

fn untriple([x, y, z]: [f64; 3]) -> Value {
    json!({ "x": x, "y": y, "z": z })
}

fn dimension(value: &Value) -> Option<(&str, &Value)> {
    let fields = value.as_object().filter(|fields| fields.len() == 2)?;
    Some((fields.get("kind")?.as_str()?, fields.get("value")?))
}

fn driven(value: &Value) -> Option<Operand> {
    let ("parameter", id) = dimension(value)? else {
        return None;
    };
    Some(Operand::Driven(id.as_str()?.to_owned()))
}

/// The operand of the property of `form` for `value`, or `None` where the
/// property cannot hold it. `length` is the number of millimetres of a layer
/// unit.
pub(crate) fn operand(form: Form, value: &Value, length: f64) -> Option<Operand> {
    let literal = || match dimension(value)? {
        ("literal", value) => Some(value),
        _ => None,
    };
    let real =
        |factor: f64| driven(value).or_else(|| Some(Operand::Real(literal()?.as_f64()? * factor)));
    Some(match form {
        Form::Token(allowed) => {
            let text = value.as_str()?;
            let token = camel(text);
            if snake(&token) != text || !allowed.contains(&token.as_str()) {
                return None;
            }
            Operand::Token(token)
        }
        Form::Text => Operand::Text(value.as_str()?.to_owned()),
        Form::LengthDimension => {
            driven(value).or_else(|| Some(Operand::Real(literal()?.as_f64()? / length)))?
        }
        Form::AngleDimension => real(180.0 / std::f64::consts::PI)?,
        Form::RatioDimension => real(1.0)?,
        Form::CountDimension => {
            driven(value).or_else(|| Some(Operand::Count(literal()?.as_i64()?)))?
        }
        Form::BooleanDimension => Operand::Bool(literal()?.as_bool()?),
        Form::Point => Operand::Point(triple(value)?.map(|value| value / length)),
        Form::Direction => Operand::Direction(triple(value)?),
    })
}

/// The record form of `operand`: the inverse of [`operand`].
pub(crate) fn restored(form: Form, operand: Operand, length: f64) -> Value {
    let literal = |value: Value| json!({ "kind": "literal", "value": value });
    match (form, operand) {
        (_, Operand::Driven(id)) => json!({ "kind": "parameter", "value": id }),
        (_, Operand::Token(token)) => Value::from(snake(&token)),
        (_, Operand::Text(text)) => Value::from(text),
        (Form::AngleDimension, Operand::Real(value)) => literal(Value::from(value.to_radians())),
        (Form::RatioDimension, Operand::Real(value)) => literal(Value::from(value)),
        (_, Operand::Real(value)) => literal(Value::from(value * length)),
        (_, Operand::Count(value)) => literal(Value::from(value)),
        (_, Operand::Bool(value)) => literal(Value::from(value)),
        (_, Operand::Point(point)) => untriple(point.map(|value| value * length)),
        (_, Operand::Direction(direction)) => untriple(direction),
    }
}

#[cfg(test)]
mod tests;
