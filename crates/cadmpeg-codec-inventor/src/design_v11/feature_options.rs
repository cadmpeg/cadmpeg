// SPDX-License-Identifier: Apache-2.0
//! Resolved source facts whose typed v11 operation cannot state them.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::design::{PmDcUnitDimension, ReadParameter};
use crate::loss::InventorLossCode;

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    options: &BTreeMap<FeatureId, NativeOptions>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for (id, facts) in options {
        let feature = ir
            .design
            .features
            .binary_search_by(|feature| feature.id.cmp(id))
            .ok()
            .map(|index| &mut ir.design.features[index]);
        let target = feature.and_then(|feature| feature.definition.operation.native_options_mut());
        if let Some(target) = target {
            ctx.charge_entities(
                cadmpeg_core::decode::u64_from_index(facts.len()),
                "state Inventor feature options",
            )?;
            target.extend(facts.clone());
        } else {
            let names = facts
                .keys()
                .map(cadmpeg_ir::design::names::CodecName::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(InventorLossCode::FeatureDesignOperationNative.note(format!(
                "Feature {id} has resolved source facts {names} that its design operation cannot state."
            )));
        }
    }
    Ok(())
}

pub(super) fn parameter_option(read: &ReadParameter) -> NativeOption {
    match read.dimension {
        PmDcUnitDimension::Length => NativeOption::Length(Dimension::Parameter(read.id.clone())),
        PmDcUnitDimension::Angle => NativeOption::Angle(Dimension::Parameter(read.id.clone())),
        PmDcUnitDimension::Dimensionless => {
            NativeOption::Real(Dimension::Parameter(read.id.clone()))
        }
        PmDcUnitDimension::Mass | PmDcUnitDimension::Time | PmDcUnitDimension::Force => {
            NativeOption::text(format!("var:{}", read.name))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::ids::ParameterId;

    #[test]
    fn a_parameter_of_mass_time_or_force_stays_named_in_the_options() {
        for dimension in [
            PmDcUnitDimension::Mass,
            PmDcUnitDimension::Time,
            PmDcUnitDimension::Force,
        ] {
            let read = ReadParameter {
                id: ParameterId::mint("inventor:design:parameter#load".to_owned()).expect("id"),
                owner: None,
                name: "load".into(),
                formula: crate::test_support::formula("1", &[]),
                dimension,
                number: None,
                symbol: None,
                native_ref: "inventor:record:parameter#load".to_owned(),
            };
            assert_eq!(
                parameter_option(&read),
                NativeOption::text("var:load".to_owned())
            );
        }
    }
}
