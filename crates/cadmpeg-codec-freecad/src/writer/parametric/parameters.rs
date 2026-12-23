// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{evaluate, Value};
use cadmpeg_ir::design::expr::{AddOp, BinaryOp, Constant, MulOp, Node, UnaryOp, WriterExpression};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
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
}

struct Pending<'a> {
    row: usize,
    content: String,
    quantity: Quantity,
    node: &'a Node<ParameterRef>,
    remaining: usize,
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

fn local(reference: &ParameterRef) -> Option<&ParameterId> {
    match reference {
        ParameterRef {
            target: RefTarget::Parameter(id),
            through: None,
        } => Some(id),
        _ => None,
    }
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
        _ => return Err(unsupported("unsupported spreadsheet expression")),
    })
}

impl Parameters {
    pub(super) fn lower(
        records: &[DesignParameter],
        scope: &ProductDefinitionId,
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
            if let Some(unit) = &parameter.unit {
                if unit_type(unit)?.1 != quantity {
                    return Err(refuse(
                        "declared unit does not match the parameter quantity",
                    ));
                }
            }
            let node = match &parameter.definition {
                ParameterDefinition::Expression(expression) => {
                    let WriterExpression::Neutral(node) = expression.for_design_writer("fcstd")
                    else {
                        return Err(refuse("untranslated Expression::Source"));
                    };
                    node
                }
                ParameterDefinition::Driven => return Err(refuse("driven parameter")),
                _ => return Err(refuse("unsupported parameter definition")),
            };
            if node.depth() > formula::MAX_NESTING {
                return Err(refuse("spreadsheet expression nesting limit"));
            }
            let mut remaining = 0;
            let text = render(node, &mut |target| {
                let row = *rows.get(target).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "parameter {id}: unresolved parameter reference to {target}"
                    ))
                })?;
                dependents.entry(row).or_default().push(id);
                remaining += 1;
                Ok(row)
            })
            .map_err(|error| match error {
                CodecError::NotImplemented(reason) => refuse(&reason),
                other => other,
            })?;
            formula::parse(&text).map_err(|_| refuse("unsupported FreeCAD formula"))?;
            pending.insert(
                id,
                Pending {
                    row: rows[id],
                    content: format!("={text}"),
                    quantity,
                    node,
                    remaining,
                },
            );
            if remaining == 0 {
                ready.push(id);
            }
        }
        // Only evaluated definitions can supply a dependent's initial value, never input caches.
        let mut cells = BTreeMap::<ParameterId, Cell>::new();
        while let Some(id) = ready.pop() {
            let Some(entry) = pending.remove(id) else {
                return Err(unsupported(format!("repeated parameter {id}")));
            };
            let result = evaluate(entry.node, &mut |reference| {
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
    use cadmpeg_ir::design::expr::{Expression, Neutral};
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
        let parameters = Parameters::lower(records, scope).unwrap();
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
            Parameters::lower(records, scope),
            Err(CodecError::NotImplemented(_))
        ));
        records.remove(0);
        assert!(matches!(
            Parameters::lower(records, scope),
            Err(CodecError::Malformed(_))
        ));
    }
}
