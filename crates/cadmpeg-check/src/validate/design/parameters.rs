// SPDX-License-Identifier: Apache-2.0
//! A design parameter's value in a configuration (§5.11, §5.12, §5.13), and
//! the references its expression reads.

use cadmpeg_ir::design::configuration::{DesignConfiguration, ParameterLookup, Stated};
use cadmpeg_ir::design::expr_eval::boolean_parameter_value;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::queries::design::DesignRecords;

pub(super) fn boolean_in<'a>(
    index: &DesignRecords<'a>,
    chain: &[&'a DesignConfiguration],
    parameter: &ParameterId,
) -> Option<bool> {
    boolean_parameter_value(chain, parameter, index)
}

pub(super) fn cache_in<'a>(
    index: &DesignRecords<'a>,
    chain: &[&'a DesignConfiguration],
    parameter: &ParameterId,
) -> Option<&'a ParameterValue> {
    index.cache_over(
        index.parameters.get(parameter.as_str())?,
        chain.iter().map(|level| &level.overrides.parameters),
        Stated::of(chain),
    )
}
