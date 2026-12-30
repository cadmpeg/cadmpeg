// SPDX-License-Identifier: Apache-2.0
//! A PMI dimension's bound nominal (part 10, §8): the nominal's quantity is
//! the kind of the parameter it binds, a length, an angle, an area, or
//! dimensionless, and it agrees with `dimension` as a literal nominal's
//! quantity does.

use std::collections::BTreeMap;

use super::error;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::pmi::{PmiDimension, PmiQuantity};
use cadmpeg_ir::report::check::Finding;

#[derive(Default)]
pub(super) struct ResolvedNominal {
    pub(super) quantity: Option<PmiQuantity>,
    pub(super) number: Option<f64>,
}

pub(super) struct BoundParameters<'a> {
    design: BTreeMap<&'a str, &'a DesignParameter>,
}

impl<'a> BoundParameters<'a> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        Self {
            design: ir
                .design
                .parameters
                .iter()
                .map(|parameter| (parameter.id.as_str(), parameter))
                .collect(),
        }
    }

    pub(super) fn design(&self, id: &str) -> Option<&'a DesignParameter> {
        self.design.get(id).copied()
    }

    pub(super) fn nominal(&self, dimension: &PmiDimension) -> ResolvedNominal {
        match dimension.nominal.as_ref() {
            Some(Dimension::Literal(value)) => ResolvedNominal {
                quantity: Some(value.quantity),
                number: Some(value.value.get()),
            },
            Some(Dimension::Parameter(id) | Dimension::Negated(id)) => {
                let parameter = self.design(id.as_str());
                ResolvedNominal {
                    quantity: parameter.and_then(|p| bound_quantity(p.kind.as_ref()?)),
                    number: parameter.and_then(|p| match p.value.as_ref() {
                        Some(ParameterValue::Number(size)) => Some(size.get()),
                        _ => None,
                    }),
                }
            }
            None => ResolvedNominal::default(),
        }
    }
}

pub(super) fn bound_quantity(kind: &ValueKind) -> Option<PmiQuantity> {
    match kind {
        ValueKind::Quantity(Quantity::LENGTH) => Some(PmiQuantity::Length),
        ValueKind::Quantity(Quantity::ANGLE) => Some(PmiQuantity::Angle),
        ValueKind::Quantity(Quantity::REAL) => Some(PmiQuantity::Ratio),
        ValueKind::Quantity(Quantity::AREA) => Some(PmiQuantity::Area),
        ValueKind::Quantity(_)
        | ValueKind::Integer
        | ValueKind::Boolean
        | ValueKind::Text
        | ValueKind::Native(_) => None,
    }
}

pub(super) fn check_bound_nominal(
    parameters: &BoundParameters<'_>,
    annotation: &str,
    dimension: &PmiDimension,
    findings: &mut Vec<Finding>,
) {
    let Some(Dimension::Parameter(id) | Dimension::Negated(id)) = &dimension.nominal else {
        return;
    };
    let Some(parameter) = parameters.design.get(id.as_str()) else {
        error(
            findings,
            annotation,
            cadmpeg_ir::rule!(
                "pmi.dimension-nominal-binds-no-parameter-document",
                "dimension nominal binds {id}, which is no parameter of the document"
            ),
        );
        return;
    };
    let Some(kind) = &parameter.kind else { return };
    let quantity = match bound_quantity(kind) {
        Some(quantity) => quantity,
        None if matches!(kind, ValueKind::Native(_)) => return,
        None => {
            error(
                findings,
                annotation,
                cadmpeg_ir::rule!("pmi.dimension-nominal-binds-kind-no-length", 
                    "dimension nominal binds {id}, whose kind is no length, angle, area, or dimensionless quantity"
                ),
            );
            return;
        }
    };
    if dimension
        .dimension
        .quantity()
        .is_some_and(|expected| expected != quantity)
    {
        error(
            findings,
            annotation,
            cadmpeg_ir::rule!(
                "pmi.dimension-nominal-binds-kind-disagrees-dimension",
                "dimension nominal binds {id}, whose kind disagrees with the dimension's kind"
            ),
        );
    }
}
