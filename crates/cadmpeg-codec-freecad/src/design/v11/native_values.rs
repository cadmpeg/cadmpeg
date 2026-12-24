// SPDX-License-Identifier: Apache-2.0
//! Values of operations that remain native in the design layer.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{state_option, NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::report::loss::LossNote;

use super::Source;
use crate::design::feature::ReadFeature;
use crate::design::operation::ReadOperation;
use crate::design::stored::StoredParameter;
use crate::facts::{codec_name, option};
use crate::loss::FreecadLossCode;

pub(super) fn project(
    features: &mut [Feature],
    read: &BTreeMap<&FeatureId, &ReadFeature>,
    parameters: &[DesignParameter],
    stored_parameters: &[StoredParameter],
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) {
    let mut by_owner = BTreeMap::<(&FeatureId, &str), Option<&DesignParameter>>::new();
    for parameter in parameters {
        let (Some(ParameterOwner::Feature(owner)), Some(name)) =
            (&parameter.owner, &parameter.name)
        else {
            continue;
        };
        by_owner
            .entry((owner, name.as_str()))
            .and_modify(|entry| *entry = None)
            .or_insert(Some(parameter));
    }
    let stored_parameters = stored_parameters
        .iter()
        .filter_map(|parameter| Some((parameter.owner.as_ref()?, parameter.name.as_str())))
        .collect::<BTreeSet<_>>();
    let composite = source.composite_properties();
    for feature in features {
        let Some(source_feature) = read.get(&feature.id).copied() else {
            continue;
        };
        let refine = feature.definition.refine;
        let fuzzy_stated = feature.definition.fuzzy_tolerance.is_some();
        let suppressed = feature.suppressed.clone();
        let FeatureOperation::Native { native_options, .. } = &mut feature.definition.operation
        else {
            continue;
        };
        if let Some(proxy) = source.property(&source_feature.object, "Proxy") {
            for value in proxy.values() {
                for (name, value) in &value.attributes {
                    let key = match name.as_str() {
                        "class" => cadmpeg_ir::codec_name!("fcstd:Proxy.class"),
                        "module" => cadmpeg_ir::codec_name!("fcstd:Proxy.module"),
                        _ => continue,
                    };
                    native_options.insert(key, NativeOption::text(value.as_str()));
                }
            }
        }
        let literal = |name: &str| option(source.property(&source_feature.object, name)?);
        let mut omitted = Vec::new();
        if let Some(parameters) = source_feature.operation.native_parameters() {
            for name in parameters.keys() {
                if (name.as_str() == "Refine" && refine.is_some())
                    || (name.as_str() == "FuzzyTolerance" && fuzzy_stated)
                    || (name.as_str() == "Suppressed" && suppressed.is_some())
                {
                    continue;
                }
                if !insert(
                    native_options,
                    &feature.id,
                    name.as_str(),
                    literal(name.as_str()),
                    &by_owner,
                    &stored_parameters,
                ) {
                    omitted.push(name.as_str().to_owned());
                }
            }
        }
        for name in source_feature.state.keys() {
            if name.as_str() == "Suppressed" && suppressed.is_some() {
                continue;
            }
            let Some(key) = codec_name(name.as_str()) else {
                omitted.push(name.as_str().to_owned());
                continue;
            };
            if native_options.contains_key(&key) {
                continue;
            }
            if !insert(
                native_options,
                &feature.id,
                name.as_str(),
                literal(name.as_str()),
                &by_owner,
                &stored_parameters,
            ) {
                omitted.push(name.as_str().to_owned());
            }
        }
        if matches!(source_feature.operation, ReadOperation::Native(_)) {
            for property in composite
                .get(source_feature.object.as_str())
                .into_iter()
                .flatten()
            {
                let stated = codec_name(&property.name)
                    .zip(option(property))
                    .is_some_and(|(key, value)| state_option(native_options, key, value));
                if !stated {
                    omitted.push(property.name.clone());
                }
            }
        }
        if !omitted.is_empty() {
            losses.push(FreecadLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {}: {} are not stated in the design operation.",
                feature.id,
                omitted.join(", ")
            )));
        }
    }
}

fn insert(
    options: &mut NativeOptions,
    owner: &FeatureId,
    name: &str,
    literal: Option<NativeOption>,
    parameters: &BTreeMap<(&FeatureId, &str), Option<&DesignParameter>>,
    legacy: &BTreeSet<(&FeatureId, &str)>,
) -> bool {
    let Some(key) = codec_name(name) else {
        return false;
    };
    let value = match parameters.get(&(owner, name)) {
        Some(Some(parameter)) => NativeOption::of_parameter(parameter).filter(|bound| {
            literal
                .as_ref()
                .is_none_or(|value| std::mem::discriminant(bound) == std::mem::discriminant(value))
        }),
        Some(None) => None,
        None if legacy.contains(&(owner, name)) => None,
        None => literal,
    };
    let Some(value) = value else { return false };
    state_option(options, key, value)
}
