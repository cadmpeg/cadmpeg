// SPDX-License-Identifier: Apache-2.0
//! The stored line formats and adjustments of a view's cosmetic records.
//!
//! No member states a line style, a weight, or a color, so each stored field
//! is an option of the view: `CosmeticEdges.Style` lists the `Style` of each
//! record of `CosmeticEdges`, in record order.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{BlankText, NativeOption};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector3;
use roxmltree::Node;

use crate::facts::codec_name;
use crate::native::parse_finite;

#[derive(Clone, Copy)]
pub(crate) enum Form {
    Integer,
    /// An integer from zero to this value.
    Choice(i64),
    Real,
    Bool,
    Text,
    Color,
    Guid,
    Vector,
    Items {
        count: &'static str,
        item: &'static str,
        form: &'static Form,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Required,
    Optional,
    /// At most one of these fields ends the record, after its geometry.
    Last,
}

#[derive(Clone, Copy)]
pub(crate) struct Field {
    pub(crate) name: &'static str,
    pub(crate) form: Form,
    pub(crate) place: Place,
    /// Whether the field is an option of the view.
    option: bool,
}

/// A field that the record always stores and that is no option of the view.
pub(crate) const fn field(name: &'static str, form: Form) -> Field {
    Field {
        name,
        form,
        place: Place::Required,
        option: false,
    }
}

const fn option(name: &'static str, form: Form) -> Field {
    Field {
        option: true,
        ..field(name, form)
    }
}

const fn last(name: &'static str) -> Field {
    Field {
        place: Place::Last,
        ..option(name, Form::Integer)
    }
}

const fn texts(name: &'static str, count: &'static str, item: &'static str) -> Field {
    let form = &Form::Text;
    option(name, Form::Items { count, item, form })
}

/// Each record of a view's lists with its fields in stored order. The geometry
/// that a `GeometryType` announces follows that field and is not listed.
const RECORDS: &[(&str, &[Field])] = &[
    (
        "CosmeticEdge",
        &[
            option("Style", Form::Integer),
            option("Weight", Form::Real),
            option("Color", Form::Color),
            field("Visible", Form::Bool),
            field("GeometryType", Form::Integer),
            last("LineNumber"),
        ],
    ),
    (
        "CenterLine",
        &[
            field("Start", Form::Vector),
            field("End", Form::Vector),
            option("Mode", Form::Choice(2)),
            option("HShift", Form::Real),
            option("VShift", Form::Real),
            option("Rotate", Form::Real),
            option("Extend", Form::Real),
            option("Type", Form::Choice(2)),
            option("Flip", Form::Bool),
            texts("Faces", "FaceCount", "Face"),
            texts("Edges", "EdgeCount", "Edge"),
            texts("CLPoints", "CLPointCount", "CLPoint"),
            option("Style", Form::Integer),
            option("Weight", Form::Real),
            option("Color", Form::Color),
            field("Visible", Form::Bool),
            field("GeometryType", Form::Integer),
            last("LineNumber"),
            last("ISOLineNumber"),
        ],
    ),
    (
        "CosmeticVertex",
        &[
            option("Point", Form::Vector),
            field("Extract", Form::Integer),
            option("HLRVisible", Form::Bool),
            field("Ref3D", Form::Integer),
            option("IsCenter", Form::Bool),
            field("Cosmetic", Form::Bool),
            field("CosmeticLink", Form::Integer),
            field("CosmeticTag", Form::Text),
            Field {
                place: Place::Optional,
                ..field("VertexTag", Form::Guid)
            },
            option("PermaPoint", Form::Vector),
            option("LinkGeom", Form::Integer),
            option("Color", Form::Color),
            option("Size", Form::Real),
            option("Style", Form::Integer),
            option("Visible", Form::Bool),
            option("Tag", Form::Guid),
        ],
    ),
    (
        "GeomFormat",
        &[
            option("GeomIndex", Form::Integer),
            option("Style", Form::Integer),
            option("Weight", Form::Real),
            option("Color", Form::Color),
            option("Visible", Form::Bool),
            last("LineNumber"),
            last("ISOLineNumber"),
        ],
    ),
];

/// The record that a property of this type lists.
pub(crate) fn record_tag(property_type: &str) -> Option<&'static str> {
    let listed = crate::property_type::property_type(property_type)?
        .root?
        .strip_suffix("List")?;
    RECORDS
        .iter()
        .find(|(tag, _)| *tag == listed)
        .map(|(tag, _)| *tag)
}

pub(crate) fn fields(record_tag: &str) -> &'static [Field] {
    RECORDS
        .iter()
        .find(|(tag, _)| *tag == record_tag)
        .map_or(&[], |(_, fields)| *fields)
}

const BASE_GEOMETRY: &[Field] = &[
    field("GeomType", Form::Integer),
    field("ExtractType", Form::Integer),
    field("EdgeClass", Form::Integer),
    field("HLRVisible", Form::Bool),
    field("Reversed", Form::Bool),
    field("Ref3D", Form::Integer),
    field("Cosmetic", Form::Bool),
    field("Source", Form::Integer),
    field("SourceIndex", Form::Integer),
    field("CosmeticTag", Form::Text),
];

const CIRCLE: &[Field] = &[field("Center", Form::Vector), field("Radius", Form::Real)];

const ARC_OF_CIRCLE: &[Field] = &[
    field("Center", Form::Vector),
    field("Radius", Form::Real),
    field("Start", Form::Vector),
    field("End", Form::Vector),
    field("Middle", Form::Vector),
    field("StartAngle", Form::Real),
    field("EndAngle", Form::Real),
    field("Clockwise", Form::Bool),
    field("Large", Form::Bool),
];

const GENERIC: &[Field] = &[field(
    "Points",
    Form::Items {
        count: "PointsCount",
        item: "Point",
        form: &Form::Vector,
    },
)];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeometryShape {
    Circle,
    ArcOfCircle,
    Generic,
}

/// The shape kind, `BaseGeom` fields, and branch-specific fields that follow `GeometryType`.
pub(crate) fn geometry_kind(
    kind: i64,
) -> Option<(GeometryShape, &'static [Field], &'static [Field])> {
    let (shape, fields) = match kind {
        1 => (GeometryShape::Circle, CIRCLE),
        2 => (GeometryShape::ArcOfCircle, ARC_OF_CIRCLE),
        7 => (GeometryShape::Generic, GENERIC),
        _ => return None,
    };
    Some((shape, BASE_GEOMETRY, fields))
}

/// Boolean value grammar of `TechDraw` cosmetic/format records, which store
/// either `"0"`/`"1"` or case-insensitive `"true"`/`"false"`.
pub(crate) fn techdraw_bool(value: &str) -> Option<bool> {
    if value == "1" || value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value == "0" || value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

pub(crate) fn vector_coords(node: Node<'_, '_>) -> Option<[f64; 3]> {
    let [x, y, z] = ["X", "Y", "Z"].map(|name| parse_finite(node.attribute(name)?));
    Some([x?, y?, z?])
}

pub(crate) fn parse_i64(node: Node<'_, '_>) -> Option<i64> {
    node.attribute("value")?.parse().ok()
}

pub(crate) fn choice_in(record_tag: &str, field_name: &str, value: i64) -> bool {
    fields(record_tag)
        .iter()
        .find(|field| field.name == field_name)
        .is_some_and(|field| match field.form {
            Form::Choice(last) => (0..=last).contains(&value),
            _ => false,
        })
}

pub(super) fn options(
    property: &str,
    record_tag: &str,
    records: &[Node<'_, '_>],
) -> Vec<(CodecName, NativeOption)> {
    fields(record_tag)
        .iter()
        .filter(|field| field.option)
        .filter_map(|field| {
            let stored = records
                .iter()
                .map(|record| child(*record, field.name))
                .collect::<Vec<_>>();
            if stored.iter().all(Option::is_none) {
                return None;
            }
            let values = stored
                .into_iter()
                .map(|node| match node {
                    Some(node) => value(node, field.form),
                    None => BlankText::new(String::new()).map(NativeOption::Blank),
                })
                .collect::<Option<Vec<_>>>()?;
            Some((
                codec_name(&format!("{property}.{}", field.name))?,
                NativeOption::List(values),
            ))
        })
        .collect()
}

fn value(node: Node<'_, '_>, form: Form) -> Option<NativeOption> {
    let text = node.attribute("value").unwrap_or_default();
    let typed = match form {
        Form::Integer | Form::Choice(_) => {
            parse_i64(node).map(|value| NativeOption::Integer(Dimension::Literal(value)))
        }
        Form::Real => parse_finite(text)
            .and_then(FiniteReal::new)
            .map(|value| NativeOption::Real(Dimension::Literal(value))),
        Form::Bool => {
            techdraw_bool(text).map(|value| NativeOption::Bool(Dimension::Literal(value)))
        }
        Form::Text | Form::Color | Form::Guid => None,
        Form::Vector => return vector(node),
        Form::Items { form, .. } => {
            let items = node.children().filter(Node::is_element);
            return items
                .map(|item| value(item, *form))
                .collect::<Option<Vec<_>>>()
                .map(NativeOption::List);
        }
    };
    typed.or_else(|| Some(NativeOption::text(text)))
}

fn vector(node: Node<'_, '_>) -> Option<NativeOption> {
    vector_coords(node)
        .and_then(|[x, y, z]| FiniteVector3::new(cadmpeg_ir::math::Vector3 { x, y, z }))
        .map(NativeOption::Vector)
        .or_else(|| {
            let texts = ["X", "Y", "Z"].map(|name| node.attribute(name).unwrap_or_default());
            Some(NativeOption::text(texts.join(" ")))
        })
}

pub(crate) fn child<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    name: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|n| n.has_tag_name(name))
}

#[cfg(test)]
mod tests;
