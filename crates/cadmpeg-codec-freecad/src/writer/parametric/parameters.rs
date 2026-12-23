// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::parameter_flattened;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{evaluate, Value};
use cadmpeg_ir::design::expr::{
    AddOp, BinaryOp, Constant, Expression, Function, MulOp, Node, UnaryOp, WriterExpression,
};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};

use super::{omitted_fields, unsupported};
use crate::builder::FcstdDocumentBuilder;
use crate::design::cell_content::formula;
use crate::writer::synthesis::value;

#[derive(Clone, Debug)]
pub(super) struct LengthValue {
    pub(super) mm: f64,
    pub(super) expression: Option<String>,
}

pub(super) struct Parameters(BTreeMap<ParameterId, Cell>);

struct Cell {
    row: usize,
    content: String,
    quantity: Quantity,
    canonical: FiniteReal,
    /// The cell holds the stored value in place of the expression.
    stored: bool,
}

struct Pending<'a> {
    row: usize,
    content: String,
    quantity: Quantity,
    source: CellSource<'a>,
    remaining: usize,
}

/// What a cell's content states.
enum CellSource<'a> {
    Formula(&'a Node<ParameterRef>),
    /// The parameter's stored value, in canonical units.
    Stored(FiniteReal),
}

/// The formula content of a stored value: a number in the canonical units of
/// its quantity.
fn literal(value: FiniteReal, quantity: Quantity) -> String {
    let units = [
        ("mm", quantity.length),
        ("kg", quantity.mass),
        ("rad", quantity.angle),
        ("s", quantity.time),
    ]
    .into_iter()
    .filter(|(_, power)| *power != 0)
    .map(|(unit, power)| {
        if power == 1 {
            unit.to_owned()
        } else {
            format!("{unit}^{power}")
        }
    })
    .collect::<Vec<_>>();
    let number = value.get();
    match units.as_slice() {
        [] => number.to_string(),
        [unit] => format!("{number} {unit}"),
        units => format!("{number} ({})", units.join("*")),
    }
}

fn unit_type(unit: &Unit) -> Result<(f64, Quantity), CodecError> {
    match unit.0.as_slice() {
        [] => Ok((1.0, Quantity::REAL)),
        [factor] if factor.power.get() == 1 => {
            let (scale, quantity) = factor.symbol.canonical();
            if quantity == Quantity::LENGTH || quantity == Quantity::ANGLE {
                return Ok((scale, quantity));
            }
            Err(unsupported(
                "expected length, angle or dimensionless quantity",
            ))
        }
        _ => Err(unsupported("compound parameter unit")),
    }
}

/// The quantity of a unit of any powers.
fn unit_quantity(unit: &Unit) -> Option<Quantity> {
    unit.0.iter().try_fold(Quantity::REAL, |held, factor| {
        let (_, quantity) = factor.symbol.canonical();
        let power = factor.power.get();
        (0..power.unsigned_abs()).try_fold(held, |held, _| held.combined(quantity, power.signum()))
    })
}

fn local(reference: &ParameterRef) -> Option<&ParameterId> {
    match reference {
        ParameterRef {
            target: RefTarget::Parameter(id),
            through: None,
        } => Some(id),
        _ => None,
    }
}

/// The `FreeCAD` function of the same value, for each function that has one.
/// `FreeCAD` has no sign function.
const fn function_name(function: Function) -> Option<&'static str> {
    Some(match function {
        Function::Sin => "sin",
        Function::Cos => "cos",
        Function::Tan => "tan",
        Function::Asin => "asin",
        Function::Acos => "acos",
        Function::Atan => "atan",
        Function::Atan2 => "atan2",
        Function::Sqrt => "sqrt",
        Function::Abs => "abs",
        Function::Exp => "exp",
        Function::Ln => "log",
        Function::Log10 => "log10",
        Function::Min => "min",
        Function::Max => "max",
        Function::Floor => "floor",
        Function::Ceil => "ceil",
        Function::Round => "round",
        Function::Trunc => "trunc",
        Function::Mod => "mod",
        Function::Sign => return None,
    })
}

/// A Boolean expression as the condition of a `FreeCAD` conditional, which
/// takes a number other than zero as true. Conjunctions are conditionals:
/// `FreeCAD` has had `and`, `or`, and `not` only since 1.0.
fn condition(
    node: &Node<ParameterRef>,
    row: &mut dyn FnMut(&ParameterId) -> Result<usize, CodecError>,
) -> Result<String, CodecError> {
    Ok(match node {
        Node::Boolean(value) => i32::from(*value).to_string(),
        Node::Unary {
            op: UnaryOp::Not,
            operand,
        } => format!("({} ? 0 : 1)", condition(operand, row)?),
        Node::All(operands) => {
            let mut text = String::from("1");
            for operand in operands.iter().rev() {
                text = format!("({} ? {text} : 0)", condition(operand, row)?);
            }
            text
        }
        Node::Any(operands) => {
            let mut text = String::from("0");
            for operand in operands.iter().rev() {
                text = format!("({} ? 1 : {text})", condition(operand, row)?);
            }
            text
        }
        Node::Binary { op, left, right } => {
            let symbol = match op {
                BinaryOp::Equal => "==",
                BinaryOp::NotEqual => "!=",
                BinaryOp::Less => "<",
                BinaryOp::LessEqual => "<=",
                BinaryOp::Greater => ">",
                BinaryOp::GreaterEqual => ">=",
                BinaryOp::Power => return Err(unsupported("a number as a condition")),
            };
            format!("({} {symbol} {})", render(left, row)?, render(right, row)?)
        }
        _ => return Err(unsupported("unsupported spreadsheet condition")),
    })
}

fn render(
    node: &Node<ParameterRef>,
    row: &mut dyn FnMut(&ParameterId) -> Result<usize, CodecError>,
) -> Result<String, CodecError> {
    Ok(match node {
        Node::Number { value, unit } => {
            let (scale, _) = unit_type(unit)?;
            let number = value.get();
            match unit.0.first().map(|factor| factor.symbol) {
                None => number.to_string(),
                Some(
                    UnitSymbol::Grad | UnitSymbol::Arcmin | UnitSymbol::Arcsec | UnitSymbol::Rev,
                ) => {
                    format!("{} rad", number * scale)
                }
                Some(symbol) => format!("{number} {}", symbol.name()),
            }
        }
        Node::Reference(reference) => {
            let id = local(reference)
                .ok_or_else(|| unsupported("external or occurrence parameter reference"))?;
            format!("A{}", row(id)?)
        }
        Node::Constant(Constant::Pi) => "pi".into(),
        Node::Constant(Constant::E) => "e".into(),
        Node::Unary {
            op: UnaryOp::Negate,
            operand,
        } => format!("-({})", render(operand, row)?),
        Node::Sum { first, rest } => {
            let mut text = format!("({}", render(first, row)?);
            for (op, operand) in rest {
                text.push_str(match op {
                    AddOp::Add => " + ",
                    AddOp::Subtract => " - ",
                });
                text.push_str(&render(operand, row)?);
            }
            text.push(')');
            text
        }
        Node::Product { first, rest } => {
            let mut text = format!("({}", render(first, row)?);
            for (op, operand) in rest {
                text.push_str(match op {
                    MulOp::Multiply => " * ",
                    MulOp::Divide => " / ",
                });
                text.push_str(&render(operand, row)?);
            }
            text.push(')');
            text
        }
        // FreeCAD binds signs before powers and reads a power after a unit as its exponent.
        Node::Binary {
            op: BinaryOp::Power,
            left,
            right,
        } => {
            format!("(({}) ^ ({}))", render(left, row)?, render(right, row)?)
        }
        Node::Call { function, args } => {
            let name = function_name(*function).ok_or_else(|| {
                unsupported(format!("FreeCAD has no function {}", function.name()))
            })?;
            let args = args
                .iter()
                .map(|arg| render(arg, row))
                .collect::<Result<Vec<_>, _>>()?;
            // A comma is also a decimal separator.
            format!("{name}({})", args.join("; "))
        }
        Node::If { cases, otherwise } => {
            let mut text = render(otherwise, row)?;
            for (test, value) in cases.iter().rev() {
                text = format!(
                    "({} ? {} : {text})",
                    condition(test, row)?,
                    render(value, row)?
                );
            }
            text
        }
        _ => return Err(unsupported("unsupported spreadsheet expression")),
    })
}

/// The formula of `expression`, or [`CodecError::NotImplemented`] with the
/// reason where `FreeCAD` has no form for it. `row` gives the sheet row of a
/// parameter.
fn formula_of<'a>(
    expression: &'a Expression,
    row: &mut dyn FnMut(&ParameterId) -> Result<usize, CodecError>,
) -> Result<(String, &'a Node<ParameterRef>), CodecError> {
    let WriterExpression::Neutral(node) = expression.for_design_writer("fcstd") else {
        return Err(unsupported("untranslated Expression::Source"));
    };
    if node.depth() > formula::MAX_NESTING {
        return Err(unsupported("spreadsheet expression nesting limit"));
    }
    let text = render(node, row)?;
    formula::parse(&text).map_err(|_| unsupported("unsupported FreeCAD formula"))?;
    Ok((text, node))
}

impl Parameters {
    pub(super) fn lower(
        records: &[DesignParameter],
        scope: &ProductDefinitionId,
        losses: &mut Vec<LossNote>,
    ) -> Result<Self, CodecError> {
        const SHEET_ROWS: usize = 16_384;
        if records.len() > SHEET_ROWS {
            return Err(unsupported(
                "parameter count exceeds the FreeCAD sheet row limit",
            ));
        }
        let by_id: BTreeMap<_, _> = records.iter().map(|p| (&p.id, p)).collect();
        if by_id.len() != records.len() {
            return Err(CodecError::malformed("duplicate parameter id"));
        }
        let rows: BTreeMap<_, _> = by_id.keys().copied().zip(1..).collect();
        let mut pending = BTreeMap::new();
        let mut dependents = BTreeMap::<usize, Vec<&ParameterId>>::new();
        let mut ready = Vec::new();
        let mut flattened = Vec::new();
        for (id, parameter) in by_id {
            let refuse = |reason: &str| unsupported(format!("parameter {id}: {reason}"));
            if &parameter.scope != scope || !parameter.native_options.is_empty() {
                return Err(refuse("foreign scope or unsupported parameter options"));
            }
            if parameter.tolerance.is_some() || parameter.display.is_some() {
                return Err(refuse("unsupported dimension tolerance or display"));
            }
            let Some(ValueKind::Quantity(quantity)) = parameter.kind else {
                return Err(refuse("expected a typed numeric quantity"));
            };
            if parameter
                .unit
                .as_ref()
                .is_some_and(|unit| unit_quantity(unit) != Some(quantity))
            {
                return Err(refuse(
                    "declared unit does not match the parameter quantity",
                ));
            }
            let expression = match &parameter.definition {
                ParameterDefinition::Expression(expression) => expression,
                ParameterDefinition::Driven => return Err(refuse("driven parameter")),
                _ => return Err(refuse("unsupported parameter definition")),
            };
            let mut references = Vec::new();
            let formula = formula_of(expression, &mut |target| {
                let row = *rows.get(target).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "parameter {id}: unresolved parameter reference to {target}"
                    ))
                })?;
                references.push(row);
                Ok(row)
            });
            let (text, source) = match (formula, &parameter.value) {
                (Ok((text, node)), _) => (text, CellSource::Formula(node)),
                (Err(CodecError::NotImplemented(reason)), Some(ParameterValue::Number(value))) => {
                    flattened.push(format!("{id} ({reason})"));
                    references.clear();
                    (literal(*value, quantity), CellSource::Stored(*value))
                }
                (Err(CodecError::NotImplemented(reason)), _) => return Err(refuse(&reason)),
                (Err(error), _) => return Err(error),
            };
            let remaining = references.len();
            for row in references {
                dependents.entry(row).or_default().push(id);
            }
            pending.insert(
                id,
                Pending {
                    row: rows[id],
                    content: format!("={text}"),
                    quantity,
                    source,
                    remaining,
                },
            );
            if remaining == 0 {
                ready.push(id);
            }
        }
        losses.extend(parameter_flattened(
            "FCStd",
            "writes these parameters as their stored values: a spreadsheet cell has no form for \
             their expressions",
            flattened,
        ));
        // A formula supplies its evaluated value, never its input cache.
        let mut cells = BTreeMap::<ParameterId, Cell>::new();
        while let Some(id) = ready.pop() {
            let Some(entry) = pending.remove(id) else {
                return Err(unsupported(format!("repeated parameter {id}")));
            };
            let (value, quantity, stored) = match entry.source {
                CellSource::Stored(value) => (value, entry.quantity, true),
                CellSource::Formula(node) => {
                    let result = evaluate(node, &mut |reference| {
                        let cell = cells.get(local(reference)?)?;
                        Some(Value::Number {
                            value: cell.canonical,
                            quantity: cell.quantity,
                        })
                    })
                    .map_err(|error| unsupported(format!("parameter {id}: {error}")))?;
                    let Value::Number { value, quantity } = result else {
                        return Err(unsupported(format!("parameter {id}: expected a number")));
                    };
                    (value, quantity, false)
                }
            };
            if quantity != entry.quantity {
                return Err(unsupported(format!(
                    "parameter {id}: incompatible expression quantity"
                )));
            }
            cells.insert(
                id.clone(),
                Cell {
                    row: entry.row,
                    content: entry.content,
                    quantity,
                    canonical: value,
                    stored,
                },
            );
            for dependent in dependents.remove(&entry.row).into_iter().flatten() {
                let Some(next) = pending.get_mut(dependent) else {
                    return Err(unsupported(format!("repeated parameter {dependent}")));
                };
                next.remaining -= 1;
                if next.remaining == 0 {
                    ready.push(dependent);
                }
            }
        }
        if let Some((id, _)) = pending.first_key_value() {
            return Err(unsupported(format!("parameter {id}: cyclic reference")));
        }
        Ok(Self(cells))
    }

    /// The cell of parameter `id` holds the stored value of the parameter.
    pub(super) fn holds_stored_value(&self, id: &ParameterId) -> bool {
        self.0.get(id).is_some_and(|cell| cell.stored)
    }

    pub(super) fn report_sheet(&self, sheet: &Spreadsheet, losses: &mut Vec<LossNote>) {
        let remapped = sheet.cells().iter().any(|cell| {
            cell.address.col() != 1
                || self
                    .0
                    .get(&cell.parameter)
                    .is_none_or(|entry| usize::try_from(cell.address.row()) != Ok(entry.row))
        });
        omitted_fields(
            losses,
            sheet.id.as_str(),
            &[
                (remapped, "original cell addresses"),
                (!sheet.column_widths().is_empty(), "column widths"),
                (!sheet.row_heights().is_empty(), "row heights"),
                (!sheet.merged_ranges().is_empty(), "merged ranges"),
                (sheet.native_ref.is_some(), "sheet native reference"),
            ],
        );
    }

    pub(super) fn length(&self, dimension: &Dimension<Length>) -> Result<LengthValue, CodecError> {
        match dimension {
            Dimension::Literal(value) => Ok(LengthValue {
                mm: value.get(),
                expression: None,
            }),
            Dimension::Parameter(id) | Dimension::Negated(id) => {
                let cell = self
                    .0
                    .get(id)
                    .filter(|c| c.quantity == Quantity::LENGTH)
                    .ok_or_else(|| unsupported(format!("unresolved length parameter {id}")))?;
                let mm = cell.canonical.get();
                let (mm, sign) = match dimension {
                    Dimension::Negated(_) => (-mm, "-"),
                    _ => (mm, ""),
                };
                Ok(LengthValue {
                    mm,
                    expression: Some(format!("{sign}Parameters.p_{}", cell.row)),
                })
            }
        }
    }

    pub(super) fn emit(&self, builder: &mut FcstdDocumentBuilder) -> Result<(), CodecError> {
        if self.0.is_empty() {
            return Ok(());
        }
        let mut children = vec![value("XLinks", &[("count", "0".into())], vec![])];
        children.extend(self.0.values().map(|cell| {
            value(
                "Cell",
                &[
                    ("address", format!("A{}", cell.row)),
                    ("alias", format!("p_{}", cell.row)),
                    ("content", cell.content.clone()),
                ],
                vec![],
            )
        }));
        builder
            .add_object("Parameters", "Spreadsheet::Sheet")?
            .add_property(
                "Parameters",
                "cells",
                "Spreadsheet::PropertySheet",
                vec![value(
                    "Cells",
                    &[("Count", self.0.len().to_string()), ("xlink", "1".into())],
                    children,
                )],
            )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::expr::Neutral;
    use cadmpeg_ir::design::units::UnitFactor;
    use cadmpeg_ir::scalar::NonNegativeReal;
    use cadmpeg_test_support::design;
    use std::num::NonZeroI8;

    fn reference(target: ParameterId) -> ParameterDefinition {
        ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Reference(
            ParameterRef {
                target: RefTarget::Parameter(target),
                through: None,
            },
        ))))
    }

    #[test]
    fn references_use_the_expression_and_stable_cell_ids() {
        let mut ir = design::cube();
        let first = design::push_length::<Length>(&mut ir, "Pad", "a", 1.0);
        design::push_length::<Length>(&mut ir, "Pad", "b", 2.0);
        design::push_length::<Length>(&mut ir, "Pad", "c", 3.0);
        let scope = &ir.design.scopes[0].definition;
        let records = &mut ir.design.parameters;
        for (record, name) in records.iter_mut().zip(["A1", "mm", "Label"]) {
            record.name = NonBlankString::new(name);
        }
        records[0].definition = reference(records[1].id.clone());
        records[1].definition = reference(records[2].id.clone());
        records[2].definition =
            ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Unary {
                op: UnaryOp::Negate,
                operand: Box::new(Node::Number {
                    value: NonNegativeReal::new(5.0).unwrap(),
                    unit: Unit(vec![UnitFactor {
                        symbol: UnitSymbol::Cm,
                        power: NonZeroI8::new(1).unwrap(),
                    }]),
                }),
            })));
        records.reverse();
        let parameters = Parameters::lower(records, scope, &mut Vec::new()).unwrap();
        let value = parameters.length(&first).unwrap();
        assert_eq!(value.mm, -50.0);
        assert_eq!(value.expression.as_deref(), Some("Parameters.p_1"));
        let mut builder = FcstdDocumentBuilder::new("References");
        parameters.emit(&mut builder).unwrap();
        let decoded = builder.build().unwrap();
        let sheet = &decoded.design.spreadsheets[0];
        assert_eq!(sheet.cells().len(), 3);
        for (index, cell) in sheet.cells().iter().enumerate() {
            let param = decoded
                .design
                .parameters
                .iter()
                .find(|p| p.id == cell.parameter)
                .unwrap();
            assert_eq!(
                param.name.as_ref().unwrap().as_str(),
                format!("p_{}", index + 1)
            );
            if let Some(next) = sheet.cells().get(index + 1) {
                assert_eq!(param.definition, reference(next.parameter.clone()));
            } else {
                assert_eq!(param.definition, records[0].definition);
            }
        }
        records[0].definition = reference(records[2].id.clone());
        assert!(matches!(
            Parameters::lower(records, scope, &mut Vec::new()),
            Err(CodecError::NotImplemented(_))
        ));
        records.remove(0);
        assert!(matches!(
            Parameters::lower(records, scope, &mut Vec::new()),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn a_stored_value_is_written_in_the_canonical_units_of_its_quantity() {
        for (quantity, text) in [
            (Quantity::REAL, "-2.5"),
            (Quantity::LENGTH, "-2.5 mm"),
            (Quantity::ANGLE, "-2.5 rad"),
            (Quantity::AREA, "-2.5 mm^2"),
            (Quantity::of(-3, 1, 0, 0), "-2.5 (mm^-3*kg)"),
        ] {
            let written = literal(FiniteReal::new(-2.5).unwrap(), quantity);
            assert_eq!(written, text);
            formula::parse(&written).expect("FreeCAD reads the content");
        }
    }
}
