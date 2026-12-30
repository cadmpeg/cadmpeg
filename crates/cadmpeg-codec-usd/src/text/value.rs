// SPDX-License-Identifier: Apache-2.0
//! Typed values: the value syntax of §7.1 read under a declared type (§7.2).
//!
//! A [`Typed`] value stores its components flat. A scalar of a tuple type
//! holds its components; an array holds its elements' components in order.
//! Floating-point components are rounded to the precision of the declared
//! type, so a `float` component holds the binary32 value the text names.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::half;
use super::syntax::{Number, Numbers, Packed, Value};

pub(crate) fn unsigned_zero<T: Copy + Default + PartialEq>(value: T) -> T {
    let zero = T::default();
    if value == zero {
        zero
    } else {
        value
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Component {
    Bool,
    U8,
    I32,
    U32,
    I64,
    U64,
    F16,
    F32,
    F64,
    String,
    Token,
    Asset,
}

impl Component {
    pub(crate) const fn is_real(self) -> bool {
        matches!(self, Self::F16 | Self::F32 | Self::F64)
    }

    pub(crate) fn holds(self, value: i128) -> bool {
        let (min, max) = match self {
            Self::U8 => (0, i128::from(u8::MAX)),
            Self::I32 => (i128::from(i32::MIN), i128::from(i32::MAX)),
            Self::U32 => (0, i128::from(u32::MAX)),
            Self::I64 => (i128::from(i64::MIN), i128::from(i64::MAX)),
            Self::U64 => (0, i128::from(u64::MAX)),
            _ => return false,
        };
        (min..=max).contains(&value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatrixOrder {
    Two,
    Three,
    Four,
}

impl MatrixOrder {
    pub(crate) const fn rows(self) -> usize {
        match self {
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
        }
    }

    pub(crate) const fn components(self) -> usize {
        match self {
            Self::Two => 4,
            Self::Three => 9,
            Self::Four => 16,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Scalar,
    Vector(usize),
    /// A quaternion `(real, i, j, k)`.
    Quaternion,
    Matrix(MatrixOrder),
}

impl Shape {
    pub(crate) const fn components(self) -> usize {
        match self {
            Self::Scalar => 1,
            Self::Vector(count) => count,
            Self::Quaternion => 4,
            Self::Matrix(order) => order.components(),
        }
    }
}

/// A value type of §7.2 with its type number in a crate layer (§9.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ValueType {
    pub(crate) name: &'static str,
    pub(crate) number: u8,
    pub(crate) component: Component,
    pub(crate) shape: Shape,
}

const fn value_type(
    number: u8,
    name: &'static str,
    component: Component,
    shape: Shape,
) -> ValueType {
    ValueType {
        name,
        number,
        component,
        shape,
    }
}

const VALUE_TYPES: [ValueType; 32] = {
    use Component as C;
    use Shape::{Matrix, Quaternion, Scalar, Vector};
    [
        ValueType::BOOL,
        value_type(2, "uchar", C::U8, Scalar),
        value_type(3, "int", C::I32, Scalar),
        value_type(4, "uint", C::U32, Scalar),
        value_type(5, "int64", C::I64, Scalar),
        value_type(6, "uint64", C::U64, Scalar),
        value_type(7, "half", C::F16, Scalar),
        value_type(8, "float", C::F32, Scalar),
        value_type(9, "double", C::F64, Scalar),
        ValueType::STRING,
        ValueType::TOKEN,
        value_type(12, "asset", C::Asset, Scalar),
        value_type(13, "matrix2d", C::F64, Matrix(MatrixOrder::Two)),
        value_type(14, "matrix3d", C::F64, Matrix(MatrixOrder::Three)),
        value_type(15, "matrix4d", C::F64, Matrix(MatrixOrder::Four)),
        value_type(16, "quatd", C::F64, Quaternion),
        value_type(17, "quatf", C::F32, Quaternion),
        value_type(18, "quath", C::F16, Quaternion),
        value_type(19, "double2", C::F64, Vector(2)),
        value_type(20, "float2", C::F32, Vector(2)),
        value_type(21, "half2", C::F16, Vector(2)),
        value_type(22, "int2", C::I32, Vector(2)),
        value_type(23, "double3", C::F64, Vector(3)),
        value_type(24, "float3", C::F32, Vector(3)),
        value_type(25, "half3", C::F16, Vector(3)),
        value_type(26, "int3", C::I32, Vector(3)),
        value_type(27, "double4", C::F64, Vector(4)),
        value_type(28, "float4", C::F32, Vector(4)),
        value_type(29, "half4", C::F16, Vector(4)),
        value_type(30, "int4", C::I32, Vector(4)),
        value_type(56, "timecode", C::F64, Scalar),
        value_type(57, "pathExpression", C::String, Scalar),
    ]
};

/// Role types: each stores the vector type of its precision suffix `h`, `f`,
/// or `d`.
const ROLES: [(&str, usize); 7] = [
    ("point3", 3),
    ("normal3", 3),
    ("vector3", 3),
    ("color3", 3),
    ("color4", 4),
    ("texCoord2", 2),
    ("texCoord3", 3),
];

impl ValueType {
    pub(crate) const BOOL: Self = value_type(1, "bool", Component::Bool, Shape::Scalar);
    pub(crate) const STRING: Self = value_type(10, "string", Component::String, Shape::Scalar);
    pub(crate) const TOKEN: Self = value_type(11, "token", Component::Token, Shape::Scalar);

    pub(crate) fn parse(name: &str) -> Option<Self> {
        let name = if name == "frame4d" { "matrix4d" } else { name };
        if let Some(found) = VALUE_TYPES.iter().find(|ty| ty.name == name) {
            return Some(*found);
        }
        let (suffix, count) = ROLES
            .iter()
            .find_map(|(role, count)| Some((name.strip_prefix(role)?, *count)))?;
        let component = match suffix {
            "h" => Component::F16,
            "f" => Component::F32,
            "d" => Component::F64,
            _ => return None,
        };
        VALUE_TYPES
            .into_iter()
            .find(|ty| ty.component == component && ty.shape == Shape::Vector(count))
    }

    pub(crate) fn numbered(number: u8) -> Option<Self> {
        VALUE_TYPES.into_iter().find(|ty| ty.number == number)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Components {
    Bools(Vec<bool>),
    Integers(Vec<i128>),
    Reals(Vec<f64>),
    Texts(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Typed {
    pub(crate) ty: ValueType,
    pub(crate) array: bool,
    pub(crate) components: Components,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TypeError {
    /// The declared type name is not a type of §7.2.
    UnknownType(String),
    Shape(&'static str),
    Range,
    Component(&'static str),
}

impl std::fmt::Display for TypeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownType(name) => write!(formatter, "type `{name}` has no value grammar"),
            Self::Shape(expected) => write!(formatter, "expected {expected}"),
            Self::Range => formatter.write_str("integer outside the range of its type"),
            Self::Component(expected) => write!(formatter, "expected {expected}"),
        }
    }
}

pub(crate) fn typed(value: &Value, type_name: &str, array: bool) -> Result<Typed, TypeError> {
    let ty = ValueType::parse(type_name).ok_or_else(|| TypeError::UnknownType(type_name.into()))?;
    let mut builder = Builder::new(ty.component);
    if array {
        match value {
            Value::List(elements) => {
                for element in elements {
                    element_components(element, ty, &mut builder)?;
                }
            }
            Value::Packed(packed) => builder.push_packed(packed, ty)?,
            _ => return Err(TypeError::Shape("a list for an array type")),
        }
    } else {
        if matches!(value, Value::List(_)) {
            return Err(TypeError::Shape("a value without `[]`"));
        }
        element_components(value, ty, &mut builder)?;
    }
    Ok(Typed {
        ty,
        array,
        components: builder.finish(),
    })
}

struct Builder {
    component: Component,
    components: Components,
}

impl Builder {
    fn new(component: Component) -> Self {
        let components = match component {
            Component::Bool => Components::Bools(Vec::new()),
            Component::F16 | Component::F32 | Component::F64 => Components::Reals(Vec::new()),
            Component::String | Component::Token | Component::Asset => {
                Components::Texts(Vec::new())
            }
            _ => Components::Integers(Vec::new()),
        };
        Self {
            component,
            components,
        }
    }

    fn push(&mut self, value: &Value) -> Result<(), TypeError> {
        match (&mut self.components, self.component) {
            (Components::Bools(out), Component::Bool) => out.push(bool_component(value)?),
            (Components::Integers(out), component) => {
                let Value::Number(number) = value else {
                    return Err(TypeError::Component("an integer"));
                };
                out.push(integer_component(*number, component)?);
            }
            (Components::Reals(out), precision) => {
                let Value::Number(number) = value else {
                    return Err(TypeError::Component("a number"));
                };
                out.push(round_to(number.float, precision));
            }
            (Components::Texts(out), Component::Asset) => match value {
                Value::Asset(text) | Value::String(text) => out.push(text.clone()),
                _ => return Err(TypeError::Component("an asset path")),
            },
            (Components::Texts(out), _) => match value {
                Value::String(text) => out.push(text.clone()),
                _ => return Err(TypeError::Component("a string")),
            },
            _ => return Err(TypeError::Component("a value of the declared type")),
        }
        Ok(())
    }

    fn push_packed(&mut self, packed: &Packed, ty: ValueType) -> Result<(), TypeError> {
        if packed.width != ty.shape.components() {
            return Err(TypeError::Shape("a tuple with one item per component"));
        }
        let number = |float: f64, integer: Option<i128>| Value::Number(Number { float, integer });
        match &packed.numbers {
            Numbers::DirectU32(values) => {
                for &v in values {
                    self.push(&number(f64::from(v), Some(i128::from(v))))?;
                }
            }
            Numbers::DirectConstU32 { value, len } => {
                for _ in 0..*len {
                    self.push(&number(f64::from(*value), Some(i128::from(*value))))?;
                }
            }
            Numbers::DirectF32(values) => {
                for &v in values {
                    self.push(&number(f64::from(v), None))?;
                }
            }
            Numbers::DirectCompressedI32 { .. } => {
                return Err(TypeError::Component("an unpacked number"))
            }
            Numbers::DirectF64(values) | Numbers::Reals(values) => {
                match (&mut self.components, self.component) {
                    (Components::Reals(out), precision) => {
                        out.extend(values.iter().map(|value| round_to(*value, precision)));
                    }
                    _ => {
                        for value in values {
                            self.push(&number(*value, None))?;
                        }
                    }
                }
            }
            Numbers::Literals { integers, floats } => {
                for (integer, float) in integers.iter().zip(floats) {
                    self.push(&number(*float, Some(*integer)))?;
                }
            }
            Numbers::Integers(values) => {
                for value in values {
                    let float = i64::try_from(*value)
                        .ok()
                        .and_then(cadmpeg_core::convert::f64_from_i64);
                    match (float, &self.components) {
                        (Some(float), _) => self.push(&number(float, Some(*value)))?,
                        (None, Components::Integers(_)) => {
                            self.push(&number(0.0, Some(*value)))?;
                        }
                        (None, _) => return Err(TypeError::Range),
                    }
                }
            }
        }
        Ok(())
    }

    fn finish(self) -> Components {
        self.components
    }
}

fn element_components(value: &Value, ty: ValueType, out: &mut Builder) -> Result<(), TypeError> {
    match ty.shape {
        Shape::Scalar => out.push(value),
        Shape::Vector(count) => tuple_components(value, count, out),
        Shape::Quaternion => tuple_components(value, 4, out),
        Shape::Matrix(order) => {
            let rows = order.rows();
            let Value::Tuple(row_values) = value else {
                return Err(TypeError::Shape("a tuple of matrix rows"));
            };
            if row_values.len() != rows {
                return Err(TypeError::Shape("one tuple per matrix row"));
            }
            for row in row_values {
                tuple_components(row, rows, out)?;
            }
            Ok(())
        }
    }
}

fn tuple_components(value: &Value, count: usize, out: &mut Builder) -> Result<(), TypeError> {
    let Value::Tuple(items) = value else {
        return Err(TypeError::Shape("a tuple"));
    };
    if items.len() != count {
        return Err(TypeError::Shape("a tuple with one item per component"));
    }
    items.iter().try_for_each(|item| out.push(item))
}

fn bool_component(value: &Value) -> Result<bool, TypeError> {
    match value {
        Value::Number(number) => Ok(number.float != 0.0 || number.float.is_nan()),
        Value::Identifier(word) => match word.to_ascii_lowercase().as_str() {
            "true" | "yes" => Ok(true),
            "false" | "no" => Ok(false),
            _ => Err(TypeError::Component("`true`, `false`, `yes`, or `no`")),
        },
        _ => Err(TypeError::Component("a boolean")),
    }
}

fn integer_component(number: Number, component: Component) -> Result<i128, TypeError> {
    let value = match number.integer {
        Some(value) => value,
        None => {
            cadmpeg_core::convert::truncate_f64_to_i128(number.float).ok_or(TypeError::Range)?
        }
    };
    if component.holds(value) {
        Ok(value)
    } else {
        Err(TypeError::Range)
    }
}

/// `value` rounded to the precision of `component` (§2.6). A `half` rounds
/// through binary32, as a binary32 value converts to binary16.
pub(crate) fn round_to(value: f64, component: Component) -> f64 {
    match component {
        Component::F16 => half::decode(half::encode(round_f32(value))),
        Component::F32 => f64::from(round_f32(value)),
        _ => value,
    }
}

pub(crate) fn round_f32(value: f64) -> f32 {
    if value.is_nan() {
        return f32::NAN;
    }
    cadmpeg_core::convert::f32_from_f64(value).unwrap_or(if value.is_sign_negative() {
        f32::NEG_INFINITY
    } else {
        f32::INFINITY
    })
}

impl Typed {
    pub(crate) const fn width(&self) -> usize {
        self.ty.shape.components()
    }

    pub(crate) fn reals(&self) -> Option<&[f64]> {
        match &self.components {
            Components::Reals(values) => Some(values),
            _ => None,
        }
    }

    pub(crate) fn integers(&self) -> Option<&[i128]> {
        match &self.components {
            Components::Integers(values) => Some(values),
            _ => None,
        }
    }

    pub(crate) fn bools(&self) -> Option<&[bool]> {
        match &self.components {
            Components::Bools(values) => Some(values),
            _ => None,
        }
    }

    pub(crate) fn texts(&self) -> Option<&[String]> {
        match &self.components {
            Components::Texts(values) => Some(values),
            _ => None,
        }
    }

    pub(crate) fn numbers(&self) -> Option<Vec<f64>> {
        match &self.components {
            Components::Reals(values) => Some(values.clone()),
            Components::Integers(values) => values
                .iter()
                .map(|value| {
                    i64::try_from(*value)
                        .ok()
                        .and_then(cadmpeg_core::convert::f64_from_i64)
                })
                .collect(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
