// SPDX-License-Identifier: Apache-2.0
//! Values of operations that remain native in the design layer, and of texts
//! that it states as sketches.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane};
use cadmpeg_ir::design::options::{state_option, NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::transform::Transform;

use super::{Document, Source};
use crate::design::feature::ReadFeature;
use crate::facts::{codec_name, option};
use crate::loss::FreecadLossCode;
use crate::native::SUPPORT_NAMES;
use crate::native::{PropertyBody, PropertyRecord};
use crate::placement::placement_matrix_unreported;

pub(super) fn project(
    features: &mut [Feature],
    sketches: &mut [Sketch],
    read: &BTreeMap<&FeatureId, &ReadFeature>,
    parameters: &[DesignParameter],
    document: &Document<'_>,
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) {
    let entries = document.entries;
    let stored_parameters = &document.read.parameters;
    let mut by_owner = BTreeMap::<(&FeatureId, &str), Option<&DesignParameter>>::new();
    for parameter in parameters {
        let (Some(ParameterOwner::Feature(owner)), Some(name)) =
            (&parameter.owner, &parameter.name)
        else {
            continue;
        };
        cadmpeg_core::decode::insert_unique(&mut by_owner, (owner, name.as_str()), parameter);
    }
    let stored_parameters = stored_parameters
        .iter()
        .filter_map(|parameter| Some((parameter.owner.as_ref()?, parameter.name.as_str())))
        .collect::<BTreeSet<_>>();
    let stored = source.stored_by(
        &read
            .values()
            .filter(|read| read.operation.native_parameters().is_some())
            .map(|read| read.object.as_str())
            .collect(),
    );
    let mut sketches = sketches
        .iter_mut()
        .map(|sketch| {
            let attached =
                matches!(&sketch.plane, SketchPlane::Placed(frame) if frame.mode.is_some());
            let stated = (&sketch.source_settings, attached);
            (sketch.id.clone(), (stated, &mut sketch.native_options))
        })
        .collect::<BTreeMap<SketchId, _>>();
    for feature in features {
        let Some(source_feature) = read.get(&feature.id).copied() else {
            continue;
        };
        let refine = feature.definition.refine;
        let fuzzy_stated = feature.definition.fuzzy_tolerance.is_some();
        let suppressed = feature.suppressed.clone();
        let placed = feature.placement.is_some();
        let (sketch, native_options) = match &mut feature.definition.operation {
            FeatureOperation::Native { native_options, .. } => (None, native_options),
            FeatureOperation::Sketch(id)
                if source_feature.operation.native_parameters().is_some() =>
            {
                let Some((stated, native_options)) = sketches.get_mut(id) else {
                    continue;
                };
                (Some(*stated), &mut **native_options)
            }
            _ => continue,
        };
        let is_stated = |name: &str| match sketch {
            None => placed && name == "Placement",
            Some((settings, attached)) => {
                name == "Placement"
                    || (attached && (name == "AttachmentOffset" || SUPPORT_NAMES.contains(&name)))
                    || codec_name(name).is_some_and(|key| settings.contains_key(&key))
            }
        };
        let proxy_held = source
            .property(&source_feature.object, "Proxy")
            .is_some_and(|proxy| project_proxy(proxy, native_options));
        let literal = |name: &str| {
            let property = source.property(&source_feature.object, name)?;
            option(property).or_else(|| vector_list_option(property, entries))
        };
        let mut omitted = Vec::new();
        if let Some(parameters) = source_feature.operation.native_parameters() {
            for name in parameters.keys() {
                if (name.as_str() == "Refine" && refine.is_some())
                    || (name.as_str() == "FuzzyTolerance" && fuzzy_stated)
                    || (name.as_str() == "Suppressed" && suppressed.is_some())
                    || is_stated(name.as_str())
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
            if (name.as_str() == "Suppressed" && suppressed.is_some()) || is_stated(name.as_str()) {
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
        if let Some(parameters) = source_feature.operation.native_parameters() {
            for property in stored
                .get(source_feature.object.as_str())
                .into_iter()
                .flatten()
            {
                let name = property.name.as_str();
                if parameters.contains_key(name)
                    || source_feature.state.contains_key(name)
                    || is_stated(name)
                    || held_elsewhere(property, proxy_held)
                {
                    continue;
                }
                let stated = codec_name(name)
                    .zip(option(property).or_else(|| vector_list_option(property, entries)))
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

fn project_proxy(property: &PropertyRecord, options: &mut NativeOptions) -> bool {
    let mut held = property.name == "Proxy"
        && property.type_name == "App::PropertyPythonObject"
        && matches!(property.body, PropertyBody::Persisted { .. })
        && !property.values().is_empty();
    for value in property.values() {
        if value.tag != crate::property_type::PYTHON_TAG {
            held = false;
            continue;
        }
        let has_state = value
            .attributes
            .get("value")
            .is_some_and(|state| !state.is_empty() && state != NO_PROXY_STATE);
        for (name, value) in &value.attributes {
            let key = match name.as_str() {
                "class" => cadmpeg_ir::codec_name!("fcstd:Proxy.class"),
                "module" => cadmpeg_ir::codec_name!("fcstd:Proxy.module"),
                "value" if has_state => cadmpeg_ir::codec_name!("fcstd:Proxy.value"),
                "encoded" if has_state => cadmpeg_ir::codec_name!("fcstd:Proxy.encoded"),
                "value" | "encoded" => continue,
                _ => {
                    held = false;
                    continue;
                }
            };
            if !state_option(options, key, NativeOption::text(value.as_str())) {
                held = false;
            }
        }
    }
    held
}

fn vector_list_option(
    property: &PropertyRecord,
    entries: &BTreeMap<String, View<'_>>,
) -> Option<NativeOption> {
    if property.type_name != "App::PropertyVectorList"
        || property
            .sole_value(crate::property_type::VECTOR_LIST_TAG)
            .is_none()
        || property.side_entries().is_empty()
    {
        return None;
    }
    let vectors =
        crate::real_list::read_property_list::<3>(property, |entry| entries.get(entry).copied())
            .ok()?;
    let items = vectors
        .into_iter()
        .map(|vector| {
            let [x, y, z] = vector.get();
            FiniteVector3::new(cadmpeg_ir::math::Vector3 { x, y, z }).map(NativeOption::Vector)
        })
        .collect::<Option<Vec<_>>>()?;
    Some(NativeOption::List(items))
}

fn held_elsewhere(property: &PropertyRecord, proxy_held: bool) -> bool {
    match property.type_name.as_str() {
        "Part::PropertyPartShape" | "Mesh::PropertyMeshKernel" | "Points::PropertyPointKernel" => {
            true
        }
        "App::PropertyExpressionEngine" => {
            matches!(property.body, PropertyBody::Persisted { .. })
        }
        "App::PropertyPlacement" => placement_matrix_unreported(property)
            .is_some_and(|frame| frame.transform() == Transform::identity()),
        "App::PropertyPythonObject" => property.name == "Proxy" && proxy_held,
        _ => false,
    }
}

const NO_PROXY_STATE: &str = "bnVsbA==";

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

#[cfg(test)]
mod tests;
