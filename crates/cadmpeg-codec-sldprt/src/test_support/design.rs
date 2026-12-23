// SPDX-License-Identifier: Apache-2.0
//! Lookups into a decoded design by name.

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::CadIr;

/// The feature named `name`.
#[track_caller]
pub(crate) fn feature<'a>(ir: &'a CadIr, name: &str) -> &'a Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .expect("a feature of the name")
}

/// The operation of the feature named `name`.
#[track_caller]
pub(crate) fn operation<'a>(ir: &'a CadIr, name: &str) -> &'a FeatureOperation {
    &feature(ir, name).definition.operation
}

/// The first parameter named `name`, whatever owns it.
#[track_caller]
pub(crate) fn parameter<'a>(ir: &'a CadIr, name: &str) -> &'a DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|stated| stated.as_str() == name)
        })
        .expect("a parameter of the name")
}

/// The parameter named `name` that the feature named `owner` owns.
#[track_caller]
pub(crate) fn owned_parameter<'a>(ir: &'a CadIr, owner: &str, name: &str) -> &'a DesignParameter {
    let owner = ParameterOwner::Feature(feature(ir, owner).id.clone());
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner.as_ref() == Some(&owner)
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|stated| stated.as_str() == name)
        })
        .expect("a parameter of the owner and name")
}
