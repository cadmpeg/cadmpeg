// SPDX-License-Identifier: Apache-2.0
//! The parameter edits of a document, as values of its retained property
//! records.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::kept_source::{admitted, read_back};
use cadmpeg_ir::codec::CodecBackend;
use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr::{Expression, Node, UnaryOp, WriterExpression};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::spreadsheet::CellAddress;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_lower::edits::{replay_expressions, unwritten_edits, DesignEdit};

use super::parameters::formula_of;
use crate::native::{ObjectRecord, PropertyRecord, ValueRecord};
use crate::writer::{read_arena, recover};

const ARENA: &str = "parameters";

/// A new text of one attribute of a property value.
struct ValueEdit {
    property: String,
    order: usize,
    attribute: &'static str,
    text: String,
}

struct WrittenParameter<'a> {
    parameter: &'a DesignParameter,
    values: Vec<ValueEdit>,
}

/// The parameters of a document that differ from its retained source.
pub(crate) struct ParameterEdits<'a> {
    edited: &'a CadIr,
    stored: CadIr,
    written: Vec<WrittenParameter<'a>>,
    refused: Vec<DesignEdit>,
}

/// Where the document stores a parameter.
enum Place<'p> {
    Cell(&'p ValueRecord),
    Constraint {
        index: usize,
        value: &'p ValueRecord,
    },
    Property(&'p ValueRecord),
}

struct Places<'p> {
    properties: HashMap<&'p str, &'p PropertyRecord>,
    engines: HashMap<&'p str, &'p PropertyRecord>,
    objects: HashMap<&'p str, &'p str>,
    cells: HashMap<&'p ParameterId, CellAddress>,
    natives: HashMap<&'p ParameterId, &'p str>,
}

impl<'p> Places<'p> {
    fn new(
        stored: &'p CadIr,
        objects: &'p [ObjectRecord],
        properties: &'p [PropertyRecord],
    ) -> Self {
        let sheets = stored.design.spreadsheets.iter();
        let parameters = stored.design.parameters.iter();
        Self {
            properties: properties.iter().map(|it| (it.id.as_str(), it)).collect(),
            engines: properties
                .iter()
                .filter(|it| it.type_name == "App::PropertyExpressionEngine")
                .map(|it| (it.owner.as_str(), it))
                .collect(),
            objects: objects
                .iter()
                .map(|it| (it.id().as_str(), it.name().as_str()))
                .collect(),
            cells: sheets
                .flat_map(cadmpeg_ir::design::spreadsheet::Spreadsheet::cells)
                .map(|cell| (&cell.parameter, cell.address))
                .collect(),
            natives: parameters
                .filter_map(|it| Some((&it.id, it.native_ref.as_ref()?.as_str())))
                .collect(),
        }
    }

    fn find(&self, id: &ParameterId) -> Option<(&'p PropertyRecord, Place<'p>)> {
        let property = *self.properties.get(self.natives.get(id)?)?;
        let values = property.values();
        let tagged = |tag: &'static str| values.iter().filter(move |value| value.tag == tag);
        let place = if let Some(address) = self.cells.get(id) {
            Place::Cell(tagged("Cell").find(|value| {
                let stated = value.attributes.get("address");
                stated.and_then(|text| CellAddress::parse(text)) == Some(*address)
            })?)
        } else if let Some((_, number)) = id.as_str().rsplit_once(":constraint:") {
            let index = number.parse::<usize>().ok()?.checked_sub(1)?;
            Place::Constraint {
                index,
                value: tagged("Constrain").nth(index)?,
            }
        } else {
            let name = format!(":{}", IdentityKey::encode_segment(&property.name));
            let root = crate::property_type::property_type(&property.type_name)?.root?;
            let value = property.sole_value(root)?;
            if !id.as_str().ends_with(&name) || !value.attributes.contains_key("value") {
                return None;
            }
            Place::Property(value)
        };
        Some((property, place))
    }

    /// The `ExpressionEngine` entries that bind the value at `place`.
    fn bindings(&self, property: &PropertyRecord, place: &Place<'_>) -> Vec<(&'p str, usize)> {
        let paths = match place {
            Place::Cell(_) => return Vec::new(),
            Place::Property(_) => vec![property.name.clone(), format!(".{}", property.name)],
            Place::Constraint { index, value } => {
                let mut paths = vec![format!("Constraints[{index}]")];
                paths.extend(constraint_name(value).map(|name| format!(".Constraints.{name}")));
                paths
            }
        };
        let Some(engine) = self.engines.get(property.owner.as_str()) else {
            return Vec::new();
        };
        engine
            .values()
            .iter()
            .filter(|value| {
                let path = value.attributes.get("path");
                value.tag == crate::property_type::EXPRESSION_TAG
                    && path.is_some_and(|path| paths.contains(path))
            })
            .map(|value| (engine.id.as_str(), value.order))
            .collect()
    }

    /// The name of a parameter in an expression of a property of `reader`.
    fn name(&self, id: &ParameterId, reader: &PropertyRecord) -> Option<String> {
        let (property, place) = self.find(id)?;
        let object = self.objects.get(property.owner.as_str())?;
        let name = match place {
            Place::Cell(value) => {
                let address = value.attributes.get("address")?;
                if property.id == reader.id {
                    return Some(address.clone());
                }
                address.clone()
            }
            Place::Constraint { value, .. } => format!("Constraints.{}", constraint_name(value)?),
            Place::Property(_) => property.name.clone(),
        };
        Some(format!("{object}.{name}"))
    }

    fn write(
        &self,
        before: &DesignParameter,
        parameter: &DesignParameter,
    ) -> Result<Vec<ValueEdit>, String> {
        let (property, place) = self
            .find(&parameter.id)
            .ok_or("no one property value holds the parameter")?;
        let bindings = self.bindings(property, &place);
        let edit = |value: &ValueRecord, attribute, text| ValueEdit {
            property: property.id.clone(),
            order: value.order,
            attribute,
            text,
        };
        let formula = |expression: &Expression| {
            formula_of(expression, &|id| self.name(id, property)).map(|(text, _)| text)
        };
        let expression = parameter.definition.expression();
        let (value, attribute, degrees) = match place {
            Place::Cell(value) => {
                if before.definition == parameter.definition {
                    return Ok(Vec::new());
                }
                let expression = expression.ok_or("a cell holds an expression only")?;
                let content = match expression {
                    Expression::Neutral(tree) => match &tree.0 {
                        Node::Text(text) => format!("'{text}"),
                        _ => format!("={}", formula(expression)?),
                    },
                    Expression::Source { .. } => format!("={}", formula(expression)?),
                };
                return Ok(vec![edit(value, "content", content)]);
            }
            Place::Constraint { value, .. } => (value, "Value", false),
            Place::Property(value) => (value, "value", true),
        };
        let mut edits = Vec::new();
        if before.definition != parameter.definition {
            let expression =
                expression.ok_or("the property states a value or an expression only")?;
            if bindings.is_empty() {
                if !is_literal(expression) {
                    return Err("the property has no expression entry".into());
                }
            } else {
                let text = formula(expression)?;
                edits.extend(bindings.iter().map(|(engine, order)| ValueEdit {
                    property: (*engine).to_owned(),
                    order: *order,
                    attribute: "expression",
                    text: text.clone(),
                }));
            }
        } else if bindings.is_empty() && parameter.definition != ParameterDefinition::Driven {
            return Ok(Vec::new());
        }
        match &parameter.value {
            Some(stated) if before.value != parameter.value => {
                let quantity = match parameter.kind {
                    Some(ValueKind::Quantity(quantity)) => Some(quantity),
                    _ => None,
                };
                let degrees = degrees && quantity == Some(Quantity::ANGLE);
                edits.push(edit(value, attribute, value_text(stated, degrees)));
            }
            Some(_) => {}
            None if bindings.is_empty() => return Err("the parameter has no value".into()),
            None => {}
        }
        Ok(edits)
    }
}

fn constraint_name(value: &ValueRecord) -> Option<&str> {
    let name = value.attributes.get("Name")?;
    let plain = |character: char| character == '_' || character.is_ascii_alphanumeric();
    let starts = name.starts_with(|first: char| first == '_' || first.is_ascii_alphabetic());
    (starts && name.chars().all(plain)).then_some(name)
}

fn is_literal(expression: &Expression) -> bool {
    let WriterExpression::Neutral(node) = expression.for_design_writer("fcstd") else {
        return false;
    };
    let node: &Node<ParameterRef> = match node {
        Node::Unary {
            op: UnaryOp::Negate,
            operand,
        } => operand,
        node => node,
    };
    matches!(node, Node::Number { .. } | Node::Boolean(_) | Node::Text(_))
}

/// `degrees` has the fewest digits that state the same angle in radians.
fn value_text(value: &ParameterValue, degrees: bool) -> String {
    match value {
        ParameterValue::Number(number) if degrees => {
            let exact = number.get().to_degrees();
            let short = format!("{exact:.12}").parse::<f64>().unwrap_or(exact);
            let same = short.to_radians().to_bits() == number.get().to_bits();
            (if same { short } else { exact }).to_string()
        }
        ParameterValue::Number(number) => number.get().to_string(),
        ParameterValue::Integer(integer) => integer.to_string(),
        ParameterValue::Boolean(flag) => flag.to_string(),
        ParameterValue::Text(text) => text.clone(),
    }
}

impl<'a> ParameterEdits<'a> {
    /// The parameters of `edited` that differ from those of `archive`, its
    /// retained source.
    pub(crate) fn read(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        edited: &'a CadIr,
        archive: &[u8],
    ) -> Result<Self, CodecError> {
        let codec = crate::FcstdCodec;
        let stored = read_back(archive, ctx.policy().limits, |ctx, root| {
            let decoded = codec.decode_impl(ctx, token, root)?;
            admitted(ctx, decoded, <crate::FcstdCodec as CodecBackend>::FORMAT)
        })?;
        let (stored, _, _) = stored.into_parts();
        let (mut written, mut refused) = (Vec::new(), Vec::new());
        if let Some(namespace) = stored.native.own(token) {
            let (objects, _) = read_arena::<ObjectRecord>(ctx, namespace, "objects")?;
            let (properties, _) = read_arena::<PropertyRecord>(ctx, namespace, "properties")?;
            let places = Places::new(&stored, &objects, &properties);
            let before = stored
                .design
                .parameters
                .iter()
                .map(|parameter| (&parameter.id, parameter))
                .collect::<BTreeMap<_, _>>();
            for parameter in &edited.design.parameters {
                let Some(before) = before.get(&parameter.id) else {
                    continue;
                };
                if before.definition == parameter.definition && before.value == parameter.value {
                    continue;
                }
                match places.write(before, parameter) {
                    Ok(values) => written.push(WrittenParameter { parameter, values }),
                    Err(why) => {
                        refused.push(DesignEdit::refused(ARENA, parameter.id.as_str(), "", why));
                    }
                }
            }
        }
        Ok(Self {
            edited,
            stored,
            written,
            refused,
        })
    }

    pub(crate) fn apply(&self, properties: &mut [PropertyRecord]) {
        let mut by_id = properties
            .iter_mut()
            .map(|property| (property.id.clone(), property))
            .collect::<HashMap<_, _>>();
        for edit in self.written.iter().flat_map(|written| &written.values) {
            let value = by_id
                .get_mut(&edit.property)
                .and_then(|property| property.values_mut())
                .and_then(|values| values.iter_mut().find(|value| value.order == edit.order));
            if let Some(value) = value {
                let attributes = &mut value.attributes;
                attributes.insert(edit.attribute.to_owned(), edit.text.clone());
            }
        }
    }

    /// The design of the retained source.
    pub(crate) fn stored(&self) -> &CadIr {
        &self.stored
    }

    /// The design edits that the written file does not hold, where it holds
    /// the properties of `kept` as the source stores them.
    pub(crate) fn unwritten(
        mut self,
        kept: &BTreeSet<String>,
    ) -> Result<Vec<DesignEdit>, CodecError> {
        let (held, left) = self.written.into_iter().partition::<Vec<_>, _>(|written| {
            let mut values = written.values.iter();
            !values.any(|value| kept.contains(&value.property))
        });
        self.refused.extend(left.iter().map(|written| {
            let why = "the property is written as the source stores it";
            DesignEdit::refused(ARENA, written.parameter.id.as_str(), "", why)
        }));
        let expressions = held
            .iter()
            .filter_map(|written| {
                let expression = written.parameter.definition.expression()?;
                Some((written.parameter.id.clone(), expression.clone()))
            })
            .collect();
        let mut replayed = self.stored.clone();
        if let Err(error) = replay_expressions(&mut replayed, expressions) {
            recover(error)?;
        }
        let stated = held
            .iter()
            .filter(|written| !written.values.is_empty())
            .flat_map(|written| {
                let id = written.parameter.id.as_str();
                [".definition", ".value"].map(|field| DesignEdit::refused(ARENA, id, field, ""))
            })
            .collect::<Vec<_>>();
        let mut dropped =
            unwritten_edits(&self.edited.design, &self.stored.design, &replayed.design)?;
        dropped.retain(|edit| {
            let covered = |other: &DesignEdit| edit.is_part_of(other);
            !stated.iter().any(covered) && !self.refused.iter().any(covered)
        });
        dropped.append(&mut self.refused);
        Ok(dropped)
    }
}
