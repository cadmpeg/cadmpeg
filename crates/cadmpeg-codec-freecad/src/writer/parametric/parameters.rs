// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{Expression, Neutral, Node, UnaryOp};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;

use super::{omitted_fields, unsupported};
use crate::builder::FcstdDocumentBuilder;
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
    canonical: f64,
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

fn literal(node: &Node<ParameterRef>) -> Result<(String, Quantity, f64), CodecError> {
    let (number, sign) = match node {
        Node::Unary {
            op: UnaryOp::Negate,
            operand,
        } => (operand.as_ref(), -1.0),
        _ => (node, 1.0),
    };
    let Node::Number { value, unit } = number else {
        return Err(unsupported(
            "expected a numeric literal or direct parameter reference",
        ));
    };
    let (scale, quantity) = unit_type(unit)?;
    let authored = sign * value.get();
    let canonical = authored * scale;
    if !canonical.is_finite() {
        return Err(unsupported("parameter exceeds the numeric range"));
    }
    let content = match unit.0.first().map(|factor| factor.symbol) {
        None => format!("={authored}"),
        Some(UnitSymbol::Grad | UnitSymbol::Arcmin | UnitSymbol::Arcsec | UnitSymbol::Rev) => {
            format!("={canonical} rad")
        }
        Some(symbol) => format!("={authored} {}", symbol.name()),
    };
    Ok((content, quantity, canonical))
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
            return Err(unsupported("duplicate parameter id"));
        }
        let mut cells = BTreeMap::new();
        let mut links = BTreeMap::new();
        for (index, (id, parameter)) in by_id.into_iter().enumerate() {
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
                ParameterDefinition::Expression(Expression::Neutral(Neutral(node))) => node,
                ParameterDefinition::Expression(Expression::Source { .. }) => {
                    return Err(refuse("untranslated Expression::Source"))
                }
                ParameterDefinition::Driven => return Err(refuse("driven parameter")),
                _ => return Err(refuse("unsupported parameter definition")),
            };
            let row = index + 1;
            if let Node::Reference(reference) = node {
                let ParameterRef {
                    target: RefTarget::Parameter(target),
                    through: None,
                } = reference
                else {
                    return Err(refuse("external or occurrence parameter reference"));
                };
                links.insert(id, (row, quantity, target));
            } else {
                let (content, actual, canonical) =
                    literal(node).map_err(|error| refuse(&error.to_string()))?;
                if actual != quantity {
                    return Err(refuse("literal has the wrong quantity"));
                }
                cells.insert(
                    id.clone(),
                    Cell {
                        row,
                        content,
                        quantity,
                        canonical,
                    },
                );
            }
        }
        // Walk each chain once. A cached value cannot prove that a reference resolves.
        while let Some((&start, _)) = links.first_key_value() {
            let mut chain = Vec::new();
            let mut next = start;
            while let Some((row, quantity, target)) = links.remove(next) {
                chain.push((next, row, quantity));
                next = target;
            }
            let Some(last) = cells.get(next) else {
                return Err(unsupported(format!(
                    "parameter {start}: cyclic or unresolved reference to {next}"
                )));
            };
            let (mut target_row, actual, canonical) = (last.row, last.quantity, last.canonical);
            for (id, row, quantity) in chain.into_iter().rev() {
                if quantity != actual {
                    return Err(unsupported(format!(
                        "parameter {id}: incompatible reference quantity"
                    )));
                }
                cells.insert(
                    id.clone(),
                    Cell {
                        row,
                        content: format!("=A{target_row}"),
                        quantity,
                        canonical,
                    },
                );
                target_row = row;
            }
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
            Dimension::Parameter(id) => {
                let cell = self
                    .0
                    .get(id)
                    .filter(|c| c.quantity == Quantity::LENGTH)
                    .ok_or_else(|| unsupported(format!("unresolved length parameter {id}")))?;
                Ok(LengthValue {
                    mm: cell.canonical,
                    expression: Some(format!("Parameters.p_{}", cell.row)),
                })
            }
            Dimension::Negated(id) => Err(unsupported(format!("negated parameter reference {id}"))),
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
            Err(CodecError::NotImplemented(_))
        ));
    }
}
