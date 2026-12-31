// SPDX-License-Identifier: Apache-2.0
//! Design parameters of the `LargeText` symbol sets, or of the neutral
//! attribute table where the section states no symbol set that reads.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{
    listed_positions, DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::FiniteReal;

use super::fields::Token;
use super::symbols::{self, Parameter};
use super::{section, Notes};
use crate::attributes::{self, Attribute, Value};
use crate::container::ContainerScan;
use crate::loss::CreoLossCode;

const PART: i64 = 2;
const FEATURE: i64 = 3;

/// The `ref_type` of a body, whose material assignment is no parameter.
const BODY: u32 = 98;

/// The `sym_class` of a symbol that states a parameter of its set.
const PARAMETER_CLASS: i64 = 39;

/// The `attr` bits that every symbol of the program holds.
const PROGRAM_ATTRIBUTES: i64 = 0x0008_8000;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stored<'a> {
    Unset(Option<Kind>),
    Real(Option<f64>),
    Text(&'a [u8]),
    Integer(i64),
    Boolean(bool),
    Unread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Integer,
    Boolean,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoredUnit<'a> {
    /// The row states that its number has no unit.
    Unitless,
    /// The table does not state whether the number has a unit.
    Unstated,
    Identifier(i64),
    Name(&'a [u8]),
}

struct Row<'a> {
    key: String,
    owner_kind: Option<i64>,
    owner: Option<i64>,
    /// The set and the slot where one list orders the rows of the owner.
    place: Option<(usize, usize)>,
    name: &'a [u8],
    value: Stored<'a>,
    unit: StoredUnit<'a>,
    description: &'a [u8],
    in_relation: bool,
}

fn symbol_value<'a>(symbol: &Parameter<'a>) -> Stored<'a> {
    match (symbol.value_kind, symbol.value) {
        (Some(0x3a), _) => Stored::Unset(None),
        (Some(0x32), Token::Real(value)) => Stored::Real(value),
        (Some(0x33), Token::Text(text)) => Stored::Text(text),
        (Some(0x34), Token::Integer(Some(value))) => Stored::Integer(value),
        (Some(0x34), Token::Integer(None)) => Stored::Unset(Some(Kind::Integer)),
        (Some(0x35), Token::Integer(Some(0))) => Stored::Boolean(false),
        (Some(0x35), Token::Integer(Some(1))) => Stored::Boolean(true),
        (Some(0x35), Token::Integer(None)) => Stored::Unset(Some(Kind::Boolean)),
        _ => Stored::Unread,
    }
}

/// Whether the stored table, class, and attribute bits of a symbol are those
/// of the parameters a person adds to the part or a feature lists.
fn is_listed(symbol: &Parameter<'_>) -> bool {
    !symbol.alternate
        && symbol.class == Some(PARAMETER_CLASS)
        && (symbol.kind != Some(PART)
            || symbol
                .attributes
                .is_some_and(|attributes| attributes & PROGRAM_ATTRIBUTES == 0))
}

fn symbol_rows<'a>(symbols: &[Parameter<'a>], notes: &mut Notes) -> Vec<Row<'a>> {
    let mut rows = Vec::new();
    for symbol in symbols {
        if matches!(symbol.kind, Some(PART | FEATURE)) && !is_listed(symbol) {
            notes.add(
                CreoLossCode::MetadataParameterOriginAssumed,
                "Symbols are assumed to be the program's own by their table, class, or attribute bits and are left out",
            );
            continue;
        }
        rows.push(Row {
            key: format!("symbol:{:06}:{:06}", symbol.set, symbol.slot),
            owner_kind: symbol.kind,
            owner: symbol.owner,
            place: Some((symbol.set, symbol.slot)),
            name: symbol.name,
            value: symbol_value(symbol),
            unit: symbol
                .unit
                .map_or(StoredUnit::Unitless, StoredUnit::Identifier),
            description: symbol.description,
            in_relation: symbol.in_relation,
        });
    }
    rows
}

fn attribute_row<'a>(index: usize, attribute: &Attribute<'a>) -> Row<'a> {
    Row {
        key: format!("attribute:{index:06}"),
        owner_kind: attribute.owner_type.map(i64::from),
        owner: attribute.owner.and_then(|owner| {
            let owner = i64::from(owner);
            if attribute.negative_owner {
                owner.checked_neg()
            } else {
                Some(owner)
            }
        }),
        place: None,
        name: attribute.name,
        value: match attribute.value {
            Value::Text(text) => Stored::Text(text),
            Value::Real(value) => Stored::Real(value),
            Value::Integer(Some(value)) => Stored::Integer(value),
            Value::Integer(None) => Stored::Unset(Some(Kind::Integer)),
            Value::Logical(Some(value)) => Stored::Boolean(value),
            Value::Logical(None) => Stored::Unread,
        },
        unit: if attribute.unit.is_empty() {
            StoredUnit::Unstated
        } else {
            StoredUnit::Name(attribute.unit)
        },
        description: &[],
        in_relation: false,
    }
}

struct Content {
    kind: Option<ValueKind>,
    unit: Option<Unit>,
    value: Option<ParameterValue>,
    literal: Option<Node<ParameterRef>>,
}

impl Content {
    const fn valueless(kind: Option<ValueKind>) -> Self {
        Self {
            kind,
            unit: None,
            value: None,
            literal: None,
        }
    }
}

fn unread(kind: Option<ValueKind>, notes: &mut Notes) -> Content {
    notes.add(
        CreoLossCode::MetadataUnread,
        "Parameter values have an unread type, number, or text encoding and are left out of their parameters",
    );
    Content::valueless(kind)
}

fn unit_symbol(unit: StoredUnit<'_>, notes: &mut Notes) -> Option<UnitSymbol> {
    match unit {
        StoredUnit::Unitless | StoredUnit::Unstated => None,
        StoredUnit::Name(name) => std::str::from_utf8(name)
            .ok()
            .and_then(crate::curve::neutral_unit),
        StoredUnit::Identifier(identifier) => {
            let symbol = match identifier {
                0 => UnitSymbol::In,
                8 => UnitSymbol::Mm,
                _ => return None,
            };
            notes.add(
                CreoLossCode::MetadataParameterUnitAssumed,
                "Parameter unit identifiers 0 and 8 are assumed to be the inch and the millimetre",
            );
            Some(symbol)
        }
    }
}

fn real(stored: Option<f64>, unit: StoredUnit<'_>, notes: &mut Notes) -> Content {
    let (kind, unit, factor) = if unit == StoredUnit::Unitless {
        (ValueKind::Quantity(Quantity::REAL), None, 1.0)
    } else if let Some(symbol) = unit_symbol(unit, notes) {
        let (factor, quantity) = symbol.canonical();
        (
            ValueKind::Quantity(quantity),
            Some(Unit::from(symbol)),
            factor,
        )
    } else {
        notes.add(
            CreoLossCode::MetadataUnitUnresolved,
            "Parameter numbers have no unit that reads and are retained unconverted",
        );
        let Some(value) = stored.and_then(FiniteReal::new) else {
            return unread(None, notes);
        };
        return Content {
            value: Some(ParameterValue::Number(value)),
            ..Content::valueless(None)
        };
    };
    let Some((number, value)) =
        stored.and_then(|number| Some((number, FiniteReal::new(number * factor)?)))
    else {
        return Content {
            unit,
            ..unread(Some(kind), notes)
        };
    };
    Content {
        kind: Some(kind),
        value: Some(ParameterValue::Number(value)),
        literal: Node::literal(number, unit.clone().unwrap_or_default()),
        unit,
    }
}

fn integer_literal(value: i64) -> Option<Node<ParameterRef>> {
    let magnitude = f64::from(u32::try_from(value.unsigned_abs()).ok()?);
    Node::literal(
        if value < 0 { -magnitude } else { magnitude },
        Unit::default(),
    )
}

fn content(row: &Row<'_>, notes: &mut Notes) -> Content {
    match row.value {
        Stored::Unset(kind) => Content::valueless(kind.map(|kind| match kind {
            Kind::Integer => ValueKind::Integer,
            Kind::Boolean => ValueKind::Boolean,
        })),
        Stored::Real(value) => real(value, row.unit, notes),
        Stored::Text(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) => Content {
                kind: Some(ValueKind::Text),
                unit: None,
                value: Some(ParameterValue::Text(text.to_owned())),
                literal: Some(Node::Text(text.to_owned())),
            },
            Err(_) => unread(Some(ValueKind::Text), notes),
        },
        Stored::Integer(value) => Content {
            kind: Some(ValueKind::Integer),
            unit: None,
            value: Some(ParameterValue::Integer(value)),
            literal: integer_literal(value),
        },
        Stored::Boolean(value) => Content {
            kind: Some(ValueKind::Boolean),
            unit: None,
            value: Some(ParameterValue::Boolean(value)),
            literal: Some(Node::Boolean(value)),
        },
        Stored::Unread => unread(None, notes),
    }
}

fn definition(
    row: &Row<'_>,
    literal: Option<Node<ParameterRef>>,
    notes: &mut Notes,
) -> ParameterDefinition {
    if row.in_relation {
        notes.add(
            CreoLossCode::MetadataUnread,
            "Parameters are named by an unread relation; their stored values are caches of it",
        );
        return ParameterDefinition::Expression(Expression::unread(ExpressionDialect::Creo));
    }
    if matches!(row.value, Stored::Unset(_)) {
        return ParameterDefinition::Unset;
    }
    ParameterDefinition::Expression(literal.map_or_else(
        || Expression::unread(ExpressionDialect::Creo),
        |literal| Expression::Neutral(Neutral(literal)),
    ))
}

#[derive(Debug, PartialEq, Eq)]
enum OwnerUnread {
    Feature,
    MissingFeature,
    Kind,
}

impl OwnerUnread {
    const fn reason(self) -> &'static str {
        match self {
            Self::Feature => "Symbols of features that the model does not hold are left out",
            Self::MissingFeature => "Symbols with no stated feature are left out",
            Self::Kind => "Symbols of a body, material, annotation, section, or other record are no design parameter and are left out",
        }
    }
}

fn owner(
    row: &Row<'_>,
    features: &BTreeMap<u32, FeatureId>,
) -> Result<Option<ParameterOwner>, OwnerUnread> {
    match (row.owner_kind, row.owner) {
        (Some(PART), None) => Ok(None),
        (Some(FEATURE), Some(feature)) => u32::try_from(feature)
            .ok()
            .and_then(|feature| features.get(&feature))
            .map(|feature| Some(ParameterOwner::Feature(feature.clone())))
            .ok_or(OwnerUnread::Feature),
        (Some(FEATURE), None) => Err(OwnerUnread::MissingFeature),
        _ => Err(OwnerUnread::Kind),
    }
}

/// The stored list that holds a parameter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    /// A parameter that the model already holds.
    Held,
    Symbols(usize),
    Attributes,
}

fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    rows: &[Row<'_>],
    notes: &mut Notes,
) -> Result<(), CodecError> {
    let scope = crate::decode::root_definition(ctx, ir)?.id.clone();
    let features = ir
        .design
        .features
        .iter()
        .filter_map(|feature| {
            let number =
                crate::identity::numbered_identity(feature.id.as_str(), "creo:model:feature#")?;
            Some((number, feature.id.clone()))
        })
        .collect::<BTreeMap<_, _>>();
    let mut named = ir
        .design
        .parameters
        .iter()
        .filter_map(|parameter| {
            Some((
                owner_key(parameter.owner.as_ref()),
                parameter.name.as_ref()?.as_str().to_owned(),
            ))
        })
        .collect::<BTreeSet<_>>();
    let mut lists = BTreeMap::new();
    let mut projected = Vec::new();
    for row in rows {
        let owner = match owner(row, &features) {
            Ok(owner) => owner,
            Err(reason) => {
                notes.add(CreoLossCode::MetadataUnread, reason.reason());
                continue;
            }
        };
        let Some(name) = std::str::from_utf8(row.name)
            .ok()
            .and_then(NonBlankString::new)
        else {
            notes.add(
                CreoLossCode::MetadataUnread,
                "Symbols with no name that reads are no parameter and are left out",
            );
            continue;
        };
        if !named.insert((owner_key(owner.as_ref()), name.as_str().to_owned())) {
            notes.add(
                CreoLossCode::MetadataUnread,
                "Symbols repeat the name of a parameter of their owner and are left out",
            );
            continue;
        }
        let content = content(row, notes);
        let place = row.place.filter(|_| owner.is_none());
        let id = crate::identity::compose_checked::<ParameterId>(
            &cadmpeg_ir::identity_namespace!("creo", "metadata", "parameter"),
            &row.key,
        )?;
        lists.insert(
            id.clone(),
            row.place
                .map_or(List::Attributes, |(set, _)| List::Symbols(set)),
        );
        projected.push(DesignParameter {
            owner,
            position: place.and_then(|(_, slot)| u32::try_from(slot).ok()),
            name: Some(name),
            kind: content.kind,
            unit: content.unit,
            value: content.value,
            comment: comment(row.description, notes),
            ..DesignParameter::new(id, scope.clone(), definition(row, content.literal, notes))
        });
    }
    if !projected.is_empty() {
        ir.scope_entry(&scope);
    }
    ir.design.parameters.append(&mut projected);
    let places = listed_positions(ir.design.parameters.iter().map(|parameter| {
        (
            owner_key(parameter.owner.as_ref()),
            lists.get(&parameter.id).copied().unwrap_or(List::Held),
            parameter.id.clone(),
            parameter.position,
        )
    }));
    for parameter in &mut ir.design.parameters {
        if parameter.position.is_some() && !places.contains_key(&parameter.id) {
            parameter.position = None;
            notes.add(
                CreoLossCode::MetadataUnread,
                "Parameters of an owner that several stored lists hold have no common order and are left without a position",
            );
        }
    }
    ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

/// The stored description; an empty one is no comment and no loss.
fn comment(description: &[u8], notes: &mut Notes) -> Option<String> {
    let Ok(text) = std::str::from_utf8(description) else {
        notes.add(
            CreoLossCode::MetadataUnread,
            "Parameter descriptions have an unread text encoding and are left out of their parameters",
        );
        return None;
    };
    (!text.is_empty()).then(|| text.to_owned())
}

fn owner_key(owner: Option<&ParameterOwner>) -> Option<String> {
    match owner? {
        ParameterOwner::Feature(feature) => Some(feature.as_str().to_owned()),
        ParameterOwner::Container(container) => Some(container.as_str().to_owned()),
        ParameterOwner::Attribute(attribute) => Some(attribute.as_str().to_owned()),
    }
}

pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    notes: &mut Notes,
) -> Result<(), CodecError> {
    if let Some(large) = section(scan, "LargeText").filter(symbols::holds_symbols) {
        if let Some(symbols) = symbols::read(large) {
            let rows = symbol_rows(&symbols, notes);
            return project(ctx, ir, &rows, notes);
        }
        notes.add(
            CreoLossCode::MetadataUnread,
            "LargeText symbol sets are incomplete; parameters use the neutral attribute table",
        );
    }
    let Some(neutral) = section(scan, "NeuPrtSld") else {
        return Ok(());
    };
    let Ok(table) = attributes::attributes(ctx, neutral)? else {
        notes.add(
            CreoLossCode::MetadataUnread,
            "The neutral parameter table is incomplete",
        );
        return Ok(());
    };
    let rows = table
        .iter()
        .flatten()
        .enumerate()
        .filter(|(_, attribute)| {
            attribute.owner_type != Some(BODY) || attribute.name != b"PTC_ASSIGNED_MATERIAL"
        })
        .map(|(index, attribute)| attribute_row(index, attribute))
        .collect::<Vec<_>>();
    project(ctx, ir, &rows, notes)
}

#[cfg(test)]
mod tests {
    use super::{attribute_row, owner, Attribute, OwnerUnread, Value, FEATURE};
    use cadmpeg_ir::design::ids::FeatureId;
    use std::collections::BTreeMap;

    #[test]
    fn a_negative_feature_number_names_no_feature() {
        let features = BTreeMap::from([(
            5,
            FeatureId::mint("creo:test:feature#5").expect("test identity"),
        )]);
        for negative_owner in [false, true] {
            let row = attribute_row(
                0,
                &Attribute {
                    name: b"WIDTH",
                    value: Value::Integer(Some(1)),
                    owner: Some(5),
                    negative_owner,
                    owner_type: u32::try_from(FEATURE).ok(),
                    unit: b"",
                    offset: 0,
                    end: 0,
                },
            );
            assert_eq!(row.owner, Some(if negative_owner { -5 } else { 5 }));
            if negative_owner {
                assert_eq!(owner(&row, &features), Err(OwnerUnread::Feature));
            } else {
                assert_eq!(
                    owner(&row, &features),
                    Ok(Some(
                        cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                            features.get(&5).unwrap().clone()
                        )
                    ))
                );
            }
        }
    }

    #[test]
    fn a_part_that_two_stored_lists_hold_states_no_places() {
        let named = |name, place| super::Row {
            key: format!("row:{name}"),
            owner_kind: Some(super::PART),
            owner: None,
            place,
            name: str::as_bytes(name),
            value: super::Stored::Integer(1),
            unit: super::StoredUnit::Unitless,
            description: &[],
            in_relation: false,
        };
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        super::project(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut ir,
            &[named("LISTED", Some((0, 0))), named("ATTRIBUTE", None)],
            &mut super::Notes::default(),
        )
        .expect("two rows project");
        let places = ir
            .design
            .parameters
            .iter()
            .map(|parameter| parameter.position)
            .collect::<Vec<_>>();
        assert_eq!(places, [None, None]);
    }
}
