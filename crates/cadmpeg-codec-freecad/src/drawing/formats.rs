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
use cadmpeg_ir::units::FiniteVector3;
use roxmltree::Node;

use crate::facts::codec_name;
use crate::native::parse_bool;

/// How a field of a record stores its value.
#[derive(Clone, Copy)]
enum Form {
    Integer,
    Real,
    Bool,
    Text,
    /// The attributes `X`, `Y`, and `Z`.
    Vector,
    /// One child element for each text.
    Texts,
}

/// The fields of a record that no member of the view states.
fn fields(record_tag: &str) -> &'static [(&'static str, Form)] {
    match record_tag {
        "CosmeticEdge" => &[
            ("Style", Form::Integer),
            ("Weight", Form::Real),
            ("Color", Form::Text),
            ("LineNumber", Form::Integer),
        ],
        "CenterLine" => &[
            ("Mode", Form::Integer),
            ("HShift", Form::Real),
            ("VShift", Form::Real),
            ("Rotate", Form::Real),
            ("Extend", Form::Real),
            ("Type", Form::Integer),
            ("Flip", Form::Bool),
            ("Faces", Form::Texts),
            ("Edges", Form::Texts),
            ("CLPoints", Form::Texts),
            ("Style", Form::Integer),
            ("Weight", Form::Real),
            ("Color", Form::Text),
            ("LineNumber", Form::Integer),
            ("ISOLineNumber", Form::Integer),
        ],
        "CosmeticVertex" => &[
            ("Point", Form::Vector),
            ("HLRVisible", Form::Bool),
            ("IsCenter", Form::Bool),
            ("PermaPoint", Form::Vector),
            ("LinkGeom", Form::Integer),
            ("Color", Form::Text),
            ("Size", Form::Real),
            ("Style", Form::Integer),
            ("Visible", Form::Bool),
            ("Tag", Form::Text),
        ],
        "GeomFormat" => &[
            ("GeomIndex", Form::Integer),
            ("Style", Form::Integer),
            ("Weight", Form::Real),
            ("Color", Form::Text),
            ("Visible", Form::Bool),
            ("LineNumber", Form::Integer),
            ("ISOLineNumber", Form::Integer),
        ],
        _ => &[],
    }
}

/// The options that state the unstated fields of the `record_tag` records of
/// the property `property`. A field that no record stores has no option. In
/// the list of another field, a record that lacks the field has the empty
/// text, and a value that is not of the field's form is its stored text.
pub(super) fn options(
    property: &str,
    record_tag: &str,
    records: &[Node<'_, '_>],
) -> Vec<(CodecName, NativeOption)> {
    fields(record_tag)
        .iter()
        .filter_map(|(field, form)| {
            let stored = records
                .iter()
                .map(|record| super::content::child(*record, field))
                .collect::<Vec<_>>();
            if stored.iter().all(Option::is_none) {
                return None;
            }
            let values = stored
                .into_iter()
                .map(|node| match node {
                    Some(node) => value(node, *form),
                    None => BlankText::new(String::new()).map(NativeOption::Blank),
                })
                .collect::<Option<Vec<_>>>()?;
            Some((
                codec_name(&format!("{property}.{field}"))?,
                NativeOption::List(values),
            ))
        })
        .collect()
}

fn value(node: Node<'_, '_>, form: Form) -> Option<NativeOption> {
    let text = node.attribute("value").unwrap_or_default();
    let typed = match form {
        Form::Integer => text
            .parse()
            .ok()
            .map(|value| NativeOption::Integer(Dimension::Literal(value))),
        Form::Real => text
            .parse()
            .ok()
            .and_then(FiniteReal::new)
            .map(|value| NativeOption::Real(Dimension::Literal(value))),
        Form::Bool => parse_bool(text).map(|value| NativeOption::Bool(Dimension::Literal(value))),
        Form::Text => None,
        Form::Vector => return vector(node),
        Form::Texts => {
            let texts = node
                .children()
                .filter(Node::is_element)
                .map(|item| NativeOption::text(item.attribute("value").unwrap_or_default()))
                .collect();
            return Some(NativeOption::List(texts));
        }
    };
    typed.or_else(|| Some(NativeOption::text(text)))
}

fn vector(node: Node<'_, '_>) -> Option<NativeOption> {
    let texts = ["X", "Y", "Z"].map(|name| node.attribute(name).unwrap_or_default());
    let [x, y, z] = texts.map(|text| text.parse::<f64>().ok());
    x.zip(y)
        .zip(z)
        .and_then(|((x, y), z)| FiniteVector3::new(cadmpeg_ir::math::Vector3 { x, y, z }))
        .map(NativeOption::Vector)
        .or_else(|| Some(NativeOption::text(texts.join(" "))))
}

#[cfg(test)]
mod tests;
