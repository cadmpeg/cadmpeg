// SPDX-License-Identifier: Apache-2.0
//! Values of operations that remain native in the design layer, and of texts
//! that it states as sketches.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::Sketch;
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::Source;
use crate::design::feature::ReadFeature;
use crate::design::operation::ReadOperation;
use crate::design::stored::StoredParameter;
use crate::loss::FreecadLossCode;

/// States the readable scalars of each source feature with no operation of its
/// own as native options: on its `Native` operation, or on the sketch that
/// states its outline. A property that is already a source setting of the sketch
/// is not repeated. A value that the options cannot hold is charged by name.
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
    let mut sketches = sketches
        .iter_mut()
        .map(|sketch| {
            let stated = (&sketch.source_settings, &mut sketch.native_options);
            (sketch.id.clone(), stated)
        })
        .collect::<BTreeMap<SketchId, _>>();
    for feature in features {
        let Some(source_feature) = read.get(&feature.id).copied() else {
            continue;
        };
        let refine = feature.definition.refine;
        let fuzzy_stated = feature.definition.fuzzy_tolerance.is_some();
        let suppressed = feature.suppressed.clone();
        let (settings, native_options) = match &mut feature.definition.operation {
            FeatureOperation::Native { native_options, .. } => (None, native_options),
            FeatureOperation::Sketch(id)
                if matches!(source_feature.operation, ReadOperation::Native(_)) =>
            {
                let Some((settings, native_options)) = sketches.get_mut(id) else {
                    continue;
                };
                (Some(*settings), &mut **native_options)
            }
            _ => continue,
        };
        let is_setting = |name: &str| {
            settings.is_some_and(|settings| {
                CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name)
                    .is_some_and(|key| settings.contains_key(&key))
            })
        };
        if let Some(proxy) = source.property(&source_feature.object, "Proxy") {
            for value in proxy.values() {
                for (name, value) in &value.attributes {
                    let key = match name.as_str() {
                        "class" => cadmpeg_ir::codec_name!("fcstd:Proxy.class"),
                        "module" => cadmpeg_ir::codec_name!("fcstd:Proxy.module"),
                        _ => continue,
                    };
                    if let Some(value) = text(value.clone()) {
                        native_options.insert(key, value);
                    }
                }
            }
        }
        let mut omitted = Vec::new();
        if let ReadOperation::Native(parameters) = &source_feature.operation {
            for (name, value) in parameters {
                if (name.as_str() == "Refine" && refine.is_some())
                    || (name.as_str() == "FuzzyTolerance" && fuzzy_stated)
                    || (name.as_str() == "Suppressed" && suppressed.is_some())
                    || is_setting(name.as_str())
                {
                    continue;
                }
                let property = source.property(&source_feature.object, name.as_str());
                let literal = property.and_then(|property| scalar(&property.type_name, value));
                if !insert(
                    native_options,
                    &feature.id,
                    name.as_str(),
                    literal,
                    &by_owner,
                    &stored_parameters,
                ) {
                    omitted.push(name.as_str().to_owned());
                }
            }
        }
        for (name, value) in &source_feature.state {
            if (name.as_str() == "Suppressed" && suppressed.is_some()) || is_setting(name.as_str())
            {
                continue;
            }
            let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name.as_str()) else {
                omitted.push(name.as_str().to_owned());
                continue;
            };
            if native_options.contains_key(&key) {
                continue;
            }
            let property = source.property(&source_feature.object, name.as_str());
            let literal = property.and_then(|property| scalar(&property.type_name, value));
            if !insert(
                native_options,
                &feature.id,
                name.as_str(),
                literal,
                &by_owner,
                &stored_parameters,
            ) {
                omitted.push(name.as_str().to_owned());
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
    let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name) else {
        return false;
    };
    let value = match parameters.get(&(owner, name)) {
        Some(Some(parameter)) => binding(parameter).filter(|bound| {
            literal
                .as_ref()
                .is_none_or(|value| std::mem::discriminant(bound) == std::mem::discriminant(value))
        }),
        Some(None) => None,
        None if legacy.contains(&(owner, name)) => None,
        None => literal,
    };
    let Some(value) = value else { return false };
    match options.entry(key) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(value);
            true
        }
        std::collections::btree_map::Entry::Occupied(entry) => entry.get() == &value,
    }
}

fn text(value: String) -> Option<NativeOption> {
    match NonBlankString::new(value.clone()) {
        Some(value) => Some(NativeOption::Text(Dimension::Literal(value))),
        None => BlankText::new(value).map(NativeOption::Blank),
    }
}

fn scalar(kind: &str, value: &str) -> Option<NativeOption> {
    Some(match kind {
        "App::PropertyBool" => {
            NativeOption::Bool(Dimension::Literal(crate::native::parse_bool(value)?))
        }
        "App::PropertyEnumeration"
        | "App::PropertyInteger"
        | "App::PropertyIntegerConstraint"
        | "App::PropertyPercent" => NativeOption::Integer(Dimension::Literal(value.parse().ok()?)),
        "App::PropertyLength" | "App::PropertyDistance" => {
            NativeOption::Length(Dimension::Literal(Length::new(value.parse().ok()?)?))
        }
        "App::PropertyAngle" => NativeOption::Angle(Dimension::Literal(Angle::new(
            value.parse::<f64>().ok()?.to_radians(),
        )?)),
        "App::PropertyFloat" | "App::PropertyFloatConstraint" | "App::PropertyPrecision" => {
            NativeOption::Real(Dimension::Literal(FiniteReal::new(value.parse().ok()?)?))
        }
        "App::PropertyString"
        | "App::PropertyFile"
        | "App::PropertyFileIncluded"
        | "App::PropertyFont"
        | "App::PropertyPath"
        | "App::PropertyUUID"
        | "App::PropertyPersistentObject" => return text(value.to_owned()),
        _ => return None,
    })
}

fn binding(parameter: &DesignParameter) -> Option<NativeOption> {
    let id = parameter.id.clone();
    Some(match parameter.kind.as_ref()? {
        ValueKind::Quantity(Quantity::LENGTH) => NativeOption::Length(Dimension::Parameter(id)),
        ValueKind::Quantity(Quantity::ANGLE) => NativeOption::Angle(Dimension::Parameter(id)),
        ValueKind::Quantity(Quantity::REAL) => NativeOption::Real(Dimension::Parameter(id)),
        ValueKind::Integer => NativeOption::Integer(Dimension::Parameter(id)),
        ValueKind::Boolean => NativeOption::Bool(Dimension::Parameter(id)),
        ValueKind::Text => NativeOption::Text(Dimension::Parameter(id)),
        ValueKind::Quantity(_) | ValueKind::Native(_) => return None,
    })
}
