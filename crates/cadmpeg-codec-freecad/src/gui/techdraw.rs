// SPDX-License-Identifier: Apache-2.0
//! The value grammars of drawing format and cosmetic records.

use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_core::CodecError;
use roxmltree::Node;

use super::property_value::{gui_list_count, validate_gui_records};
use crate::drawing_formats::{field, fields, Field, Form, Place};
use crate::native::parse_bool;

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

pub(super) fn validate_gui_techdraw_list(
    property: Node<'_, '_>,
    property_name: &str,
    record_tag: &str,
) -> Result<(), CodecError> {
    let list_tag = format!("{record_tag}List");
    let record_type = format!("TechDraw::{record_tag}");
    let root = crate::persistence::sole_tagged_element(
        property,
        &list_tag,
        format_args!("GUI property {property_name}"),
    )?;
    validate_gui_records(root, property_name, &list_tag, "record type", |record| {
        !record.has_tag_name(record_tag) || record.attribute("type") != Some(record_type.as_str())
    })?;
    for record in root.children().filter(Node::is_element) {
        Record {
            property_name,
            record_tag,
        }
        .validate(record)?;
    }
    Ok(())
}

struct Record<'a> {
    property_name: &'a str,
    record_tag: &'a str,
}

impl Record<'_> {
    fn validate(&self, record: Node<'_, '_>) -> Result<(), CodecError> {
        let stored = record
            .children()
            .filter(Node::is_element)
            .collect::<Vec<_>>();
        let mut rest = stored.as_slice();
        let fields = fields(self.record_tag);
        self.sequence(&mut rest, fields)?;
        if let Some(geometry) = stored.iter().find(|node| node.has_tag_name("GeometryType")) {
            let kind = self.integer(*geometry)?;
            let shape = match kind {
                1 => CIRCLE,
                2 => ARC_OF_CIRCLE,
                7 => GENERIC,
                _ => {
                    return Err(CodecError::NotImplemented(format!(
                        "GUI property {} TechDraw geometry has an unsupported GeometryType",
                        self.property_name
                    )))
                }
            };
            let base = rest;
            self.sequence(&mut rest, BASE_GEOMETRY)?;
            if self.integer(base[0])? != kind {
                return Err(self.error("GeometryType", "disagrees with GeomType"));
            }
            self.sequence(&mut rest, shape)?;
        }
        if let [last, after @ ..] = rest {
            if let Some(field) = fields
                .iter()
                .find(|field| field.place == Place::Last && last.has_tag_name(field.name))
            {
                self.form(*last, field.form)?;
                rest = after;
            }
        }
        match rest.first() {
            Some(extra) => Err(self.error(extra.tag_name().name(), "is out of order")),
            None => Ok(()),
        }
    }

    fn sequence(&self, rest: &mut &[Node<'_, '_>], fields: &[Field]) -> Result<(), CodecError> {
        for field in fields {
            match (field.place, *rest) {
                (Place::Last, _) => {}
                (_, [node, after @ ..]) if node.has_tag_name(field.name) => {
                    self.form(*node, field.form)?;
                    *rest = after;
                }
                (Place::Optional, _) => {}
                (Place::Required, _) => {
                    return Err(self.error(field.name, "is missing or out of order"))
                }
            }
        }
        Ok(())
    }

    fn form(&self, node: Node<'_, '_>, form: Form) -> Result<(), CodecError> {
        let name = node.tag_name().name();
        let mut children = node.children().filter(Node::is_element);
        if let Form::Items { count, item, form } = form {
            if gui_list_count(node, self.property_name, name, count)? != children.clone().count() {
                return Err(self.error(name, "count does not match its records"));
            }
            return children.try_for_each(|child| {
                if !child.has_tag_name(item) {
                    return Err(self.error(name, "has an invalid item"));
                }
                self.form(child, *form)
            });
        }
        if children.next().is_some() {
            return Err(self.error(name, "has nested values"));
        }
        let finite = |attribute: &str| {
            node.attribute(attribute)
                .and_then(crate::native::parse_finite)
                .is_some()
        };
        let valid = match form {
            Form::Integer => self.integer(node).is_ok(),
            Form::Choice(last) => (0..=last).contains(&self.integer(node)?),
            Form::Real => finite("value"),
            Form::Vector => ["X", "Y", "Z"].into_iter().all(finite),
            Form::Bool => node.attribute("value").and_then(parse_bool).is_some(),
            Form::Text => node.attribute("value").is_some(),
            Form::Color => node.attribute("value").is_some_and(is_color),
            Form::Guid => node.attribute("value").is_some_and(is_guid_hyphenated),
            Form::Items { .. } => false,
        };
        if valid {
            Ok(())
        } else {
            Err(self.error(name, "has an invalid value"))
        }
    }

    fn integer(&self, node: Node<'_, '_>) -> Result<i64, CodecError> {
        node.attribute("value")
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| self.error(node.tag_name().name(), "is not an integer"))
    }

    fn error(&self, field: &str, detail: &str) -> CodecError {
        CodecError::malformed(format_args!(
            "GUI property {} {} {field} {detail}",
            self.property_name, self.record_tag
        ))
    }
}

fn is_color(value: &str) -> bool {
    value.strip_prefix('#').is_some_and(|digits| {
        matches!(digits.len(), 6 | 8) && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}
