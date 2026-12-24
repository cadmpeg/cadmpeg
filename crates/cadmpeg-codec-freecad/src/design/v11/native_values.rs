// SPDX-License-Identifier: Apache-2.0
//! Values of operations that remain native in the design layer, and of texts
//! that it states as sketches.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane};
use cadmpeg_ir::design::options::{state_option, NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use super::Source;
use crate::attachment::SUPPORT_NAMES;
use crate::design::feature::ReadFeature;
use crate::design::stored::StoredParameter;
use crate::facts::{codec_name, option};
use crate::loss::FreecadLossCode;
use crate::native::{PropertyBody, PropertyRecord};
use crate::placement::placement_matrix_unreported;

/// States the stored properties of each source feature with no operation of
/// its own as native options: on its `Native` operation, or on the sketch that
/// states its outline. What the feature or the sketch already states is not
/// repeated. A value that the options cannot hold is charged by name.
pub(super) fn project(
    features: &mut [Feature],
    sketches: &mut [Sketch],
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
        // The frame of a sketch is its placement, and its attachment states the
        // support and the offset or reports them.
        let is_stated = |name: &str| match sketch {
            None => placed && name == "Placement",
            Some((settings, attached)) => {
                name == "Placement"
                    || (attached && (name == "AttachmentOffset" || SUPPORT_NAMES.contains(&name)))
                    || codec_name(name).is_some_and(|key| settings.contains_key(&key))
            }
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
                    || held_elsewhere(property)
                {
                    continue;
                }
                let stated = codec_name(name)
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

/// Whether the options of a feature leave `property` out with no loss. The
/// readers of shapes and of expressions report what they cannot hold, and an
/// identity placement and a proxy with no state store nothing.
fn held_elsewhere(property: &PropertyRecord) -> bool {
    match property.type_name.as_str() {
        "Part::PropertyPartShape" | "Mesh::PropertyMeshKernel" | "Points::PropertyPointKernel" => {
            true
        }
        "App::PropertyExpressionEngine" => {
            matches!(property.body, PropertyBody::Persisted { .. })
        }
        "App::PropertyPlacement" => placement_matrix_unreported(property)
            .is_some_and(|frame| frame.transform() == Transform::identity()),
        "App::PropertyPythonObject" => {
            property.name == "Proxy"
                && matches!(property.body, PropertyBody::Persisted { .. })
                && property.values().iter().all(|value| {
                    value
                        .attributes
                        .get("value")
                        .is_none_or(|state| state.is_empty() || state == NO_PROXY_STATE)
                })
        }
        _ => false,
    }
}

/// The state of a proxy that has none: `null` in Base64.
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
