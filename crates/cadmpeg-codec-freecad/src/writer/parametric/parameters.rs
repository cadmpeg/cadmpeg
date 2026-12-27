// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{dependency_cycle_broken, parameter_flattened};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef};
use cadmpeg_ir::design::expr::{
    AddOp, BinaryOp, Constant, Expression, Function, MulOp, Node, UnaryOp, WriterExpression,
};
use cadmpeg_ir::design::expr_eval::{evaluate, Value};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_lower::parameter_table::{parameter_table, NoExpression};

use super::{omitted_fields, unsupported};
use crate::builder::FcstdDocumentBuilder;
use crate::design::cell_content::formula;
use crate::design::cell_content::neutral::unit_factors;
use crate::writer::synthesis::value;

#[derive(Clone, Debug)]
pub(super) struct LengthValue {
    pub(super) mm: f64,
    pub(super) expression: Option<String>,
    pub(super) driven: bool,
}

pub(super) struct Parameters {
    cells: BTreeMap<ParameterId, Cell>,
    omitted: BTreeMap<ParameterId, String>,
}

struct Cell {
    row: usize,
    content: String,
    quantity: Quantity,
    canonical: FiniteReal,
    source: CellSource,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CellSource {
    Formula,
    Stored,
    Driven,
}

enum Unstated {
    NoForm(String),
    NoValue(String),
}

fn literal(value: FiniteReal, quantity: Quantity) -> String {
    let number = value.get();
    match unit_factors(quantity, "rad").as_slice() {
        [] => number.to_string(),
        [unit] => format!("{number} {unit}"),
        units => format!("{number} ({})", units.join("*")),
    }
}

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
        Function::Mod | Function::Sign => return None,
    })
}

/// A number with the unit of the source where `FreeCAD` names it. A revolution
/// has no name there.
fn number(value: f64, unit: &Unit) -> Result<String, String> {
    let mut value = value;
    let mut factors = Vec::new();
    for factor in &unit.0 {
        let power = factor.power.get();
        let name = match factor.symbol {
            UnitSymbol::Rev => {
                value *= 360_f64.powi(i32::from(power));
                "deg"
            }
            UnitSymbol::Grad => "gon",
            UnitSymbol::Arcmin => "M",
            UnitSymbol::Arcsec => "AS",
            symbol => symbol.name(),
        };
        factors.push(match power {
            1 => name.to_owned(),
            _ => format!("{name}^{power}"),
        });
    }
    if !value.is_finite() {
        return Err("a number past the range of a cell".into());
    }
    Ok(match factors.as_slice() {
        [] => value.to_string(),
        [name] if !name.contains('^') => format!("{value} {name}"),
        [power] => format!("({value} {power})"),
        _ => format!("({value} ({}))", factors.join("*")),
    })
}

/// A condition. `FreeCAD` has no logical operators, and reads a choice as a
/// condition only where it is an operand of a comparison.
fn condition(
    node: &Node<ParameterRef>,
    name: &dyn Fn(&ParameterId) -> Option<String>,
) -> Result<String, String> {
    let number = match node {
        Node::Boolean(value) => i32::from(*value).to_string(),
        Node::Unary {
            op: UnaryOp::Not,
            operand,
        } => format!("({} ? 0 : 1)", condition(operand, name)?),
        Node::All(operands) => operands
            .iter()
            .rev()
            .try_fold(String::from("1"), |text, operand| {
                condition(operand, name).map(|test| format!("({test} ? {text} : 0)"))
            })?,
        Node::Any(operands) => operands
            .iter()
            .rev()
            .try_fold(String::from("0"), |text, operand| {
                condition(operand, name).map(|test| format!("({test} ? 1 : {text})"))
            })?,
        Node::Binary { op, left, right } => {
            let symbol = match op {
                BinaryOp::Equal => "==",
                BinaryOp::NotEqual => "!=",
                BinaryOp::Less => "<",
                BinaryOp::LessEqual => "<=",
                BinaryOp::Greater => ">",
                BinaryOp::GreaterEqual => ">=",
                BinaryOp::Power => return Err("a number as a condition".into()),
            };
            return Ok(format!(
                "({} {symbol} {})",
                render(left, name)?,
                render(right, name)?
            ));
        }
        _ => return Err("unsupported spreadsheet condition".into()),
    };
    Ok(format!("({number} == 1)"))
}

/// The text of an operand that its function writes more than once, so nested
/// calls multiply it.
fn repeated(
    node: &Node<ParameterRef>,
    name: &dyn Fn(&ParameterId) -> Option<String>,
) -> Result<String, String> {
    const LONGEST: usize = 4096;
    let text = render(node, name)?;
    if text.len() > LONGEST {
        return Err("an operand that is too long to repeat".into());
    }
    Ok(text)
}

fn render(
    node: &Node<ParameterRef>,
    name: &dyn Fn(&ParameterId) -> Option<String>,
) -> Result<String, String> {
    Ok(match node {
        Node::Number { value, unit } => number(value.get(), unit)?,
        Node::Reference(reference) => {
            let target = reference.local().and_then(name);
            target.ok_or("external or occurrence parameter reference")?
        }
        Node::Constant(Constant::Pi) => "pi".into(),
        Node::Constant(Constant::E) => "e".into(),
        Node::Unary {
            op: UnaryOp::Negate,
            operand,
        } => format!("-({})", render(operand, name)?),
        Node::Sum { first, rest } => {
            let mut text = format!("({}", render(first, name)?);
            for (op, operand) in rest {
                text.push_str(match op {
                    AddOp::Add => " + ",
                    AddOp::Subtract => " - ",
                });
                text.push_str(&render(operand, name)?);
            }
            text.push(')');
            text
        }
        Node::Product { first, rest } => {
            let mut text = format!("({}", render(first, name)?);
            for (op, operand) in rest {
                text.push_str(match op {
                    MulOp::Multiply => " * ",
                    MulOp::Divide => " / ",
                });
                text.push_str(&render(operand, name)?);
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
            format!("(({}) ^ ({}))", render(left, name)?, render(right, name)?)
        }
        Node::Call {
            function: Function::Sign,
            args,
        } if args.len() == 1 => {
            let x = repeated(&args[0], name)?;
            // A comparison needs the unit of the operand on both sides.
            format!("(({x} > -({x})) ? 1 : (({x} < -({x})) ? -1 : 0))")
        }
        // The `mod` of FreeCAD divides the unit of the dividend by that of the divisor.
        Node::Call {
            function: Function::Mod,
            args,
        } if args.len() == 2 => {
            let (a, b) = (repeated(&args[0], name)?, repeated(&args[1], name)?);
            format!("({a} - trunc({a} / {b}) * {b})")
        }
        Node::Call { function, args } => {
            let function_name = function_name(*function)
                .ok_or_else(|| format!("FreeCAD has no function {}", function.name()))?;
            let args = args
                .iter()
                .map(|arg| render(arg, name))
                .collect::<Result<Vec<_>, _>>()?;
            // A comma is also a decimal separator.
            format!("{function_name}({})", args.join("; "))
        }
        Node::If { cases, otherwise } => {
            let mut text = render(otherwise, name)?;
            for (test, value) in cases.iter().rev() {
                text = format!(
                    "({} ? {} : {text})",
                    condition(test, name)?,
                    render(value, name)?
                );
            }
            text
        }
        _ => return Err("unsupported spreadsheet expression".into()),
    })
}

pub(super) fn formula_of<'a>(
    expression: &'a Expression,
    name: &dyn Fn(&ParameterId) -> Option<String>,
) -> Result<(String, &'a Node<ParameterRef>), String> {
    let WriterExpression::Neutral(node) = expression.for_design_writer("fcstd") else {
        return Err("untranslated Expression::Source".into());
    };
    if node.depth() > formula::MAX_NESTING {
        return Err("spreadsheet expression nesting limit".into());
    }
    let text = render(node, name)?;
    formula::parse(&text).map_err(|_| "unsupported FreeCAD formula")?;
    Ok((text, node))
}

fn check(
    parameter: &DesignParameter,
    scope: &ProductDefinitionId,
    rows: &BTreeMap<&ParameterId, usize>,
) -> Result<(), CodecError> {
    let id = &parameter.id;
    if &parameter.scope != scope {
        return Err(unsupported(format!("parameter {id}: foreign scope")));
    }
    let ParameterDefinition::Expression(Expression::Neutral(tree)) = &parameter.definition else {
        return Ok(());
    };
    let mut targets = tree
        .0
        .references()
        .into_iter()
        .filter_map(ParameterRef::local);
    match targets.find(|target| !rows.contains_key(target)) {
        Some(target) => Err(CodecError::malformed(format_args!(
            "parameter {id}: unresolved parameter reference to {target}"
        ))),
        None => Ok(()),
    }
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
        let parameters = by_id.into_values().collect::<Vec<_>>();
        for parameter in &parameters {
            check(parameter, scope, &rows)?;
        }
        let quantity = |index: usize| match parameters[index].kind {
            Some(ValueKind::Quantity(quantity)) => Some(quantity),
            _ => None,
        };
        let expressions = parameters
            .iter()
            .map(|parameter| (&parameter.id, parameter.definition.expression()))
            .collect::<Vec<_>>();
        let table = parameter_table(
            &expressions,
            |index, expression| {
                let quantity = quantity(index)
                    .ok_or_else(|| Unstated::NoForm("expected a typed numeric quantity".into()))?;
                let expression = expression.ok_or_else(|| {
                    Unstated::NoForm(match parameters[index].definition {
                        ParameterDefinition::Driven => "driven parameter".into(),
                        _ => "unsupported parameter definition".into(),
                    })
                })?;
                let (text, node) = formula_of(expression, &|target| {
                    Some(format!("A{}", rows.get(target)?))
                })
                .map_err(Unstated::NoForm)?;
                Ok((quantity, text, node))
            },
            |index, (quantity, text, node), table| {
                let evaluated = evaluate(node, &mut |reference| {
                    let cell: &Cell = table.held(reference.local()?)?;
                    Some(Value::Number {
                        value: cell.canonical,
                        quantity: cell.quantity,
                    })
                })
                .map_err(|error| Unstated::NoValue(error.to_string()))?;
                match evaluated {
                    Value::Number {
                        value: canonical,
                        quantity: found,
                    } if found == quantity => Ok(Cell {
                        row: index + 1,
                        content: format!("={text}"),
                        quantity,
                        canonical,
                        source: CellSource::Formula,
                    }),
                    Value::Number { .. } => {
                        Err(Unstated::NoValue("incompatible expression quantity".into()))
                    }
                    _ => Err(Unstated::NoValue("expected a number".into())),
                }
            },
            |index, reason| {
                let parameter = parameters[index];
                let (Some(quantity), Some(ParameterValue::Number(canonical))) =
                    (quantity(index), &parameter.value)
                else {
                    return None;
                };
                if matches!(reason, NoExpression::NoForm(Unstated::NoValue(_))) {
                    return None;
                }
                Some(Cell {
                    row: index + 1,
                    content: format!("={}", literal(*canonical, quantity)),
                    quantity,
                    canonical: *canonical,
                    source: match parameter.definition {
                        ParameterDefinition::Driven => CellSource::Driven,
                        _ => CellSource::Stored,
                    },
                })
            },
        );
        let text = |reason: &NoExpression<Unstated>| match reason {
            NoExpression::NoForm(Unstated::NoForm(reason) | Unstated::NoValue(reason)) => {
                reason.clone()
            }
            NoExpression::ReadsOmitted(read) => format!("reads omitted parameter {read}"),
            NoExpression::ClosesCycle => "cyclic reference".into(),
        };
        let mut flattened = Vec::new();
        let mut broken = Vec::new();
        let mut cells = BTreeMap::new();
        for row in table.rows {
            let id = &parameters[row.index].id;
            match row.instead {
                None => {}
                Some(NoExpression::ClosesCycle) => broken.push(id.to_string()),
                Some(reason) => flattened.push(format!("{id} ({})", text(&reason))),
            }
            cells.insert(id.clone(), row.content);
        }
        let omitted = table
            .omitted
            .iter()
            .map(|(index, reason)| (parameters[*index].id.clone(), text(reason)))
            .collect::<BTreeMap<_, _>>();
        losses.extend(parameter_flattened(
            "FCStd",
            "writes these parameters as their stored values: a spreadsheet cell has no form for \
             their expressions",
            flattened,
        ));
        losses.extend(parameter_flattened(
            "FCStd",
            "omits these parameters: they have no expression that a spreadsheet cell can hold and \
             no usable stored value",
            omitted
                .iter()
                .map(|(id, reason)| format!("{id} ({reason})")),
        ));
        losses.extend(dependency_cycle_broken(
            "FCStd",
            "writes these parameters as their stored values, each on the edge that closes a \
             cycle of parameter references, which a spreadsheet cannot hold",
            broken,
        ));
        Ok(Self { cells, omitted })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    pub(super) fn holds(&self, id: &ParameterId) -> bool {
        self.cells.contains_key(id)
    }

    pub(super) fn holds_stored_value(&self, id: &ParameterId) -> bool {
        self.cells
            .get(id)
            .is_some_and(|cell| cell.source != CellSource::Formula)
    }

    pub(super) fn report_sheet(&self, sheet: &Spreadsheet, losses: &mut Vec<LossNote>) {
        let remapped = sheet.cells().iter().any(|cell| {
            cell.address.col() != 1
                || self
                    .cells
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
                driven: false,
            }),
            Dimension::Parameter(id) | Dimension::Negated(id) => {
                let cell = self
                    .cells
                    .get(id)
                    .filter(|c| c.quantity == Quantity::LENGTH)
                    .ok_or_else(|| {
                        unsupported(match self.omitted.get(id) {
                            Some(reason) => format!("parameter {id}: {reason}"),
                            None => format!("unresolved length parameter {id}"),
                        })
                    })?;
                let mm = cell.canonical.get();
                let (mm, sign) = match dimension {
                    Dimension::Negated(_) => (-mm, "-"),
                    _ => (mm, ""),
                };
                Ok(LengthValue {
                    mm,
                    expression: Some(format!("{sign}Parameters.p_{}", cell.row)),
                    driven: cell.source == CellSource::Driven,
                })
            }
        }
    }

    pub(super) fn emit(&self, builder: &mut FcstdDocumentBuilder) -> Result<(), CodecError> {
        if self.is_empty() {
            return Ok(());
        }
        let mut children = vec![value("XLinks", &[("count", "0".into())], vec![])];
        children.extend(self.cells.values().map(|cell| {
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
                    &[
                        ("Count", self.cells.len().to_string()),
                        ("xlink", "1".into()),
                    ],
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
    use cadmpeg_ir::design::dimension::RefTarget;
    use cadmpeg_ir::design::expr::Neutral;
    use cadmpeg_ir::scalar::NonNegativeReal;
    use cadmpeg_test_support::design;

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
                    unit: Unit::from(UnitSymbol::Cm),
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
        let mut losses = Vec::new();
        let parameters = Parameters::lower(records, scope, &mut losses).unwrap();
        assert!(parameters.holds_stored_value(&records[2].id));
        assert_eq!(parameters.length(&first).unwrap().mm, 1.0);
        let codes = losses.iter().map(|loss| loss.code.local_code());
        assert_eq!(codes.collect::<Vec<_>>(), ["dependency.cycle-broken"]);
        records[2].value = None;
        let parameters = Parameters::lower(records, scope, &mut Vec::new()).unwrap();
        assert!(parameters.holds_stored_value(&records[1].id));
        assert_eq!(parameters.length(&first).unwrap().mm, 2.0);
        for record in records.iter_mut() {
            record.value = None;
        }
        let mut losses = Vec::new();
        let parameters = Parameters::lower(records, scope, &mut losses).unwrap();
        let refused = parameters.length(&first).unwrap_err().to_string();
        assert!(refused.contains("cyclic reference"), "{refused}");
        assert!(records.iter().all(|record| !parameters.holds(&record.id)));
        let codes = losses.iter().map(|loss| loss.code.local_code());
        assert_eq!(codes.collect::<Vec<_>>(), ["parameter.flattened"]);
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
