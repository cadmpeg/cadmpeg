// SPDX-License-Identifier: Apache-2.0
//! The `Parameters` spreadsheet: one aliased cell for each parameter that a
//! written property or constraint uses.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::builder::FcstdPropertyValue;
use crate::loss::FreecadLossCode;

/// The name of the generated spreadsheet object.
pub(super) const SHEET: &str = "Parameters";

/// Unit symbols that `FreeCAD` reserves; an alias must not equal one.
const RESERVED: &[&str] = &[
    "nm", "um", "mm", "cm", "dm", "m", "km", "mil", "thou", "in", "ft", "yd", "mi", "deg", "rad",
    "gon", "s", "min", "h", "g", "kg", "t", "lb", "oz", "N", "kN", "Pa", "kPa", "MPa", "J", "W",
    "V", "A", "K", "C", "F", "H", "T", "Hz", "L", "ml", "mph", "sqft", "cft", "psi", "ksi", "pi",
    "e",
];

/// The source unit suffixes that a spreadsheet cell keeps as a `FreeCAD` unit.
const UNITS: &[&str] = &["mm", "cm", "m", "um", "in", "ft", "deg", "rad"];

/// One written cell: the label in column A, the value in column B.
struct Cell {
    label: String,
    content: String,
    alias: String,
    source: Option<String>,
}

/// The cells of the `Parameters` sheet, in first-use order.
#[derive(Default)]
pub(super) struct Sheet {
    cells: Vec<Cell>,
    aliases: BTreeMap<ParameterId, String>,
    used: BTreeSet<String>,
}

/// A value of a written property: the number in the property's unit and,
/// when a parameter drives it, the expression that binds it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Bound {
    pub(super) value: f64,
    pub(super) expression: Option<String>,
    /// The parameter is driven: the source computes it from geometry.
    pub(super) driven: bool,
}

impl Bound {
    /// The value of a stored angle in degrees. The cell of an angle states
    /// its unit, so the expression is unchanged.
    pub(super) fn degrees(mut self) -> Self {
        self.value = self.value.to_degrees();
        self
    }

    /// The bound value with the opposite sign.
    pub(super) fn negated(mut self) -> Self {
        self.value = -self.value;
        self.expression = self.expression.map(|expression| format!("-({expression})"));
        self
    }

    /// The bound value scaled; the expression keeps the cell's unit.
    pub(super) fn scaled(mut self, factor: f64) -> Self {
        self.value *= factor;
        self.expression = self
            .expression
            .map(|expression| format!("{expression} * {factor}"));
        self
    }
}

fn parameter<'a>(ir: &'a CadIr, id: &ParameterId) -> Option<&'a DesignParameter> {
    ir.design
        .parameters
        .iter()
        .find(|parameter| parameter.id == *id)
}

fn identifier(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        if character.is_ascii_alphanumeric() {
            out.push(character);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_').to_owned();
    if out.starts_with(|c: char| c.is_ascii_alphabetic()) {
        out
    } else {
        format!("P_{out}")
    }
}

/// Whether `alias` reads as a cell address, such as `A1` or `AB12`.
fn is_address(alias: &str) -> bool {
    let letters = alias.chars().take_while(char::is_ascii_uppercase).count();
    letters > 0 && letters < alias.len() && alias[letters..].chars().all(|c| c.is_ascii_digit())
}

fn numeric(value: f64) -> String {
    let text = format!("{value}");
    if text.contains('e') {
        format!("{value:.17}")
    } else {
        text
    }
}

/// The cell content of a source literal `<number>[<unit>]`.
fn unit_literal(text: &str) -> Option<String> {
    let (number, rest) = text.trim().split_once('[')?;
    let unit = rest.strip_suffix(']')?;
    let number = number.trim();
    (number.parse::<f64>().is_ok() && UNITS.contains(&unit)).then(|| format!("={number} {unit}"))
}

fn source_text(parameter: &DesignParameter) -> Option<String> {
    let ParameterDefinition::Expression(Expression::Neutral(neutral)) = &parameter.definition
    else {
        return None;
    };
    let wire = cadmpeg_ir::design::expr::print(&neutral.0).ok()?;
    wire.refs.is_empty().then_some(wire.text)
}

fn number(parameter: &DesignParameter) -> Option<f64> {
    match parameter.value.as_ref()? {
        ParameterValue::Number(value) => Some(value.get()),
        ParameterValue::Integer(value) => i32::try_from(*value).ok().map(f64::from),
        ParameterValue::Boolean(_) | ParameterValue::Text(_) => None,
    }
}

impl Sheet {
    /// The alias of a written cell for `id`, writing the cell on first use.
    fn alias(
        &mut self,
        ir: &CadIr,
        id: &ParameterId,
        losses: &mut Vec<LossNote>,
    ) -> Option<String> {
        if let Some(alias) = self.aliases.get(id) {
            return Some(alias.clone());
        }
        let parameter = parameter(ir, id)?;
        let value = number(parameter)?;
        let owner = match &parameter.owner {
            Some(ParameterOwner::Feature(feature)) => ir
                .design
                .features
                .iter()
                .find(|candidate| candidate.id == *feature)
                .and_then(|feature| feature.name.clone()),
            _ => None,
        };
        let name = parameter
            .name
            .as_ref()
            .map_or_else(|| "Parameter".to_owned(), |name| name.as_str().to_owned());
        let base = identifier(&match &owner {
            Some(owner) => format!("{name}_{owner}"),
            None => name.clone(),
        });
        let mut alias = base.clone();
        let mut counter = 2;
        while self.used.contains(&alias) || RESERVED.contains(&alias.as_str()) || is_address(&alias)
        {
            alias = format!("{base}_{counter}");
            counter += 1;
        }
        let source = source_text(parameter);
        let content = match (source.as_deref().and_then(unit_literal), &parameter.kind) {
            (Some(literal), _) => literal,
            (None, Some(ValueKind::Integer)) => numeric(value.round()),
            (None, Some(ValueKind::Quantity(quantity))) if quantity.angle == 1 => {
                format!("={} deg", numeric(value.to_degrees()))
            }
            (None, Some(ValueKind::Quantity(quantity))) if quantity.length == 1 => {
                format!("={} mm", numeric(value))
            }
            _ => format!("={}", numeric(value)),
        };
        if source.as_deref().and_then(unit_literal).is_none()
            && !matches!(parameter.kind, Some(ValueKind::Integer))
            && matches!(parameter.definition, ParameterDefinition::Expression(_))
        {
            losses.push(
                FreecadLossCode::WriterParameterExpressionNotTransferred.note(format!(
                    "FCStd export writes the value of parameter {id}, not its expression"
                )),
            );
        }
        self.used.insert(alias.clone());
        self.aliases.insert(id.clone(), alias.clone());
        self.cells.push(Cell {
            label: match owner {
                Some(owner) => format!("{name}@{owner}"),
                None => name,
            },
            content,
            alias: alias.clone(),
            source: match &parameter.definition {
                ParameterDefinition::Expression(Expression::Neutral(neutral)) => {
                    cadmpeg_ir::design::expr::print(&neutral.0)
                        .ok()
                        .map(|wire| wire.text)
                }
                _ => None,
            },
        });
        Some(alias)
    }

    /// The value of `dimension` in its stored unit, bound to its cell when a
    /// parameter drives it.
    pub(super) fn bind<T: Copy + Into<f64>>(
        &mut self,
        ir: &CadIr,
        dimension: &Dimension<T>,
        losses: &mut Vec<LossNote>,
    ) -> Option<Bound> {
        let (id, sign) = match dimension {
            Dimension::Literal(value) => {
                return Some(Bound {
                    value: (*value).into(),
                    expression: None,
                    driven: false,
                })
            }
            Dimension::Parameter(id) => (id, 1.0),
            Dimension::Negated(id) => (id, -1.0),
        };
        let stored = parameter(ir, id)?;
        let value = number(stored)? * sign;
        if matches!(stored.definition, ParameterDefinition::Driven) {
            return Some(Bound {
                value,
                expression: None,
                driven: true,
            });
        }
        let alias = self.alias(ir, id, losses)?;
        Some(Bound {
            value,
            expression: Some(if sign < 0.0 {
                format!("-{SHEET}.{alias}")
            } else {
                format!("{SHEET}.{alias}")
            }),
            driven: false,
        })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// The ids of the parameters that a cell holds.
    pub(super) fn written(&self) -> impl Iterator<Item = &ParameterId> {
        self.aliases.keys()
    }

    /// The `cells` property value.
    pub(super) fn cells(&self) -> FcstdPropertyValue {
        let attributes = |pairs: &[(&str, String)]| {
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect::<BTreeMap<_, _>>()
        };
        let mut cells = vec![
            FcstdPropertyValue::element(
                "Cell",
                attributes(&[("address", "A1".into()), ("content", "'Parameter".into())]),
                vec![],
            ),
            FcstdPropertyValue::element(
                "Cell",
                attributes(&[("address", "B1".into()), ("content", "'Value".into())]),
                vec![],
            ),
            FcstdPropertyValue::element(
                "Cell",
                attributes(&[
                    ("address", "C1".into()),
                    ("content", "'Source expression".into()),
                ]),
                vec![],
            ),
        ];
        for (index, cell) in self.cells.iter().enumerate() {
            let row = index + 2;
            cells.push(FcstdPropertyValue::element(
                "Cell",
                attributes(&[
                    ("address", format!("A{row}")),
                    ("content", format!("'{}", cell.label)),
                ]),
                vec![],
            ));
            cells.push(FcstdPropertyValue::element(
                "Cell",
                attributes(&[
                    ("address", format!("B{row}")),
                    ("content", cell.content.clone()),
                    ("alias", cell.alias.clone()),
                ]),
                vec![],
            ));
            if let Some(source) = &cell.source {
                cells.push(FcstdPropertyValue::element(
                    "Cell",
                    attributes(&[
                        ("address", format!("C{row}")),
                        ("content", format!("'{source}")),
                    ]),
                    vec![],
                ));
            }
        }
        FcstdPropertyValue::element(
            "Cells",
            attributes(&[("Count", cells.len().to_string())]),
            cells,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_literal_keeps_its_unit() {
        assert_eq!(unit_literal("1.765[in]").as_deref(), Some("=1.765 in"));
        assert_eq!(unit_literal("10[mm]").as_deref(), Some("=10 mm"));
        assert_eq!(unit_literal("90[deg]").as_deref(), Some("=90 deg"));
        assert_eq!(unit_literal("$0*2"), None);
        assert_eq!(unit_literal("2[furlong]"), None);
    }

    #[test]
    fn an_alias_is_an_identifier_that_is_not_an_address() {
        assert_eq!(identifier("D1_Boss-Extrude1"), "D1_Boss_Extrude1");
        assert_eq!(identifier("3 holes"), "P_3_holes");
        assert!(is_address("AB12"));
        assert!(!is_address("D1_Boss"));
        assert!(!is_address("Width"));
    }
}
