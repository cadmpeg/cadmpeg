// SPDX-License-Identifier: Apache-2.0
//! Values of operations that remain native in the design layer.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeOwner, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::features::binders::{
    BinderConstruction, BinderCopyOnChange, BinderLifecycle, BinderOffsetJoin, BinderPlacement,
    BinderSource, BinderTarget,
};
use cadmpeg_ir::features::operation_settings::GeometryImportFormat;
use cadmpeg_ir::features::parameters::DesignParameter as LegacyParameter;
use cadmpeg_ir::features::selections::BodySelection;
use cadmpeg_ir::features::{
    Feature as LegacyFeature, FeatureId, FeatureOperation as LegacyOperation,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::{sketches, Source};
use crate::loss::FreecadLossCode;

pub(super) fn project(
    features: &mut [Feature],
    legacy: &BTreeMap<&FeatureId, &LegacyFeature>,
    targets: &sketches::Targets,
    parameters: &[DesignParameter],
    model_parameters: &[LegacyParameter],
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) {
    let stated = features
        .iter()
        .map(|feature| feature.id.clone())
        .collect::<BTreeSet<_>>();
    let mut by_native = BTreeMap::new();
    for feature in legacy.values() {
        if let Some(native) = feature.native_ref.as_deref() {
            by_native
                .entry(native)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(&feature.id));
        }
    }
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
    let legacy_parameters = model_parameters
        .iter()
        .filter_map(|parameter| Some((parameter.owner.as_ref()?, parameter.name.as_str())))
        .collect::<BTreeSet<_>>();
    for feature in features {
        let Some(source_feature) = legacy.get(&feature.id).copied() else {
            continue;
        };
        let refine = feature.definition.refine;
        let fuzzy_stated = feature.definition.fuzzy_tolerance.is_some();
        let suppressed = feature.suppressed.clone();
        let FeatureOperation::Native { native_options, .. } = &mut feature.definition.operation
        else {
            continue;
        };
        let mut omitted = Vec::new();
        let anchor = |ids: &[&FeatureId]| {
            let links = ids
                .iter()
                .map(|id| {
                    if *id == &feature.id {
                        return None;
                    }
                    Some((legacy.get(*id)?.native_ref.clone()?, Vec::new()))
                })
                .collect::<Option<Vec<_>>>()?;
            sketches::anchor(targets, &feature.id, &links)
        };
        let operation = source_feature.evaluation.definition().operation();
        if let LegacyOperation::Native { parameters, .. } = operation {
            for (name, value) in parameters {
                if (name.as_str() == "Refine" && refine.is_some())
                    || (name.as_str() == "FuzzyTolerance" && fuzzy_stated)
                    || (name.as_str() == "Suppressed" && suppressed.is_some())
                {
                    continue;
                }
                let property = source_feature
                    .native_ref
                    .as_deref()
                    .and_then(|object| source.property(object, name.as_str()));
                let literal = property.and_then(|property| scalar(&property.type_name, value));
                if !insert(
                    native_options,
                    &feature.id,
                    name.as_str(),
                    literal,
                    &by_owner,
                    &legacy_parameters,
                ) {
                    omitted.push(name.as_str().to_owned());
                }
            }
        } else {
            match operation {
                LegacyOperation::Binder {
                    sources,
                    construction,
                } => {
                    let (values, context) = binder(construction, refine.is_some());
                    for (name, value) in values {
                        if !insert(
                            native_options,
                            &feature.id,
                            name,
                            Some(value),
                            &by_owner,
                            &legacy_parameters,
                        ) {
                            omitted.push(name.to_owned());
                        }
                    }
                    if !sources.is_empty() {
                        let ids = sources
                            .iter()
                            .filter_map(|source| match &source.target {
                                BinderTarget::Feature { feature } if stated.contains(feature) => {
                                    Some(feature)
                                }
                                _ => None,
                            })
                            .collect::<Vec<_>>();
                        let (selection, missing) = match anchor(&ids) {
                            Some(at) => binder_sources(sources, &stated, legacy, at),
                            None => (None, true),
                        };
                        if let Some(selection) = selection {
                            native_options
                                .insert(cadmpeg_ir::codec_name!("fcstd:Support"), selection);
                        }
                        if missing {
                            omitted.push("binder support".to_owned());
                        }
                    }
                    if let Some(context) = context {
                        let at = match context {
                            BinderTarget::Feature { feature } => anchor(&[feature]),
                            _ => None,
                        };
                        if let Some(selection) =
                            at.and_then(|at| binder_context(context, &stated, at))
                        {
                            native_options
                                .insert(cadmpeg_ir::codec_name!("fcstd:Context"), selection);
                        } else {
                            omitted.push("binder context".to_owned());
                        }
                    }
                }
                LegacyOperation::ImportedGeometry { path, format } => {
                    let format = match format {
                        GeometryImportFormat::Step => "step",
                        GeometryImportFormat::Iges => "iges",
                        GeometryImportFormat::Brep => "brep",
                    };
                    for (name, value) in [
                        ("FileName", text(path.to_string())),
                        ("format", text(format.to_owned())),
                    ] {
                        if !insert(
                            native_options,
                            &feature.id,
                            name,
                            value,
                            &by_owner,
                            &legacy_parameters,
                        ) {
                            omitted.push(name.to_owned());
                        }
                    }
                }
                LegacyOperation::DerivedGeometry { source } => {
                    if let Some(selection) =
                        anchor(&[source]).and_then(|at| feature_selection(source, &stated, at))
                    {
                        native_options
                            .insert(cadmpeg_ir::codec_name!("fcstd:BaseFeature"), selection);
                    } else {
                        omitted.push("BaseFeature".to_owned());
                    }
                }
                LegacyOperation::RefineShape { source: selection }
                | LegacyOperation::ReverseShape { source: selection } => {
                    let target = match selection {
                        BodySelection::Native(id) => source_feature
                            .native_ref
                            .as_deref()
                            .and_then(|object| source.property(object, "Source"))
                            .filter(|property| &property.id == id)
                            .and_then(|property| match property.links() {
                                [Some(link)]
                                    if link.document().is_none()
                                        && link.subelements().is_empty() =>
                                {
                                    link.object()
                                }
                                _ => None,
                            })
                            .and_then(|object| by_native.get(object).copied().flatten()),
                        _ => None,
                    };
                    if let Some(selection) = target.and_then(|target| {
                        anchor(&[target]).and_then(|at| feature_selection(target, &stated, at))
                    }) {
                        native_options.insert(cadmpeg_ir::codec_name!("fcstd:Source"), selection);
                    } else {
                        omitted.push("Source".to_owned());
                    }
                }
                LegacyOperation::TreeNode { .. } | LegacyOperation::StoredGeometry { .. } => {}
                _ => omitted.push("operation operands".to_owned()),
            }
        }
        for (name, value) in &source_feature.source_properties {
            if name.as_str() == "Suppressed" && suppressed.is_some() {
                continue;
            }
            let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name.as_str()) else {
                omitted.push(name.as_str().to_owned());
                continue;
            };
            if native_options.contains_key(&key) {
                continue;
            }
            let property = source_feature
                .native_ref
                .as_deref()
                .and_then(|object| source.property(object, name.as_str()));
            let literal = property.and_then(|property| scalar(&property.type_name, value));
            if !insert(
                native_options,
                &feature.id,
                name.as_str(),
                literal,
                &by_owner,
                &legacy_parameters,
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
    Some(match &parameter.kind {
        ValueKind::Quantity(Quantity::LENGTH) => NativeOption::Length(Dimension::Parameter(id)),
        ValueKind::Quantity(Quantity::ANGLE) => NativeOption::Angle(Dimension::Parameter(id)),
        ValueKind::Quantity(Quantity::REAL) => NativeOption::Real(Dimension::Parameter(id)),
        ValueKind::Integer => NativeOption::Integer(Dimension::Parameter(id)),
        ValueKind::Boolean => NativeOption::Bool(Dimension::Parameter(id)),
        ValueKind::Text => NativeOption::Text(Dimension::Parameter(id)),
        ValueKind::Quantity(_) | ValueKind::Native(_) => return None,
    })
}

fn binder(
    construction: &BinderConstruction,
    refine_stated: bool,
) -> (Vec<(&'static str, NativeOption)>, Option<&BinderTarget>) {
    let flag = |value| NativeOption::Bool(Dimension::Literal(value));
    let integer = |value| NativeOption::Integer(Dimension::Literal(value));
    match construction {
        BinderConstruction::Shape { trace_support } => {
            (vec![("TraceSupport", flag(*trace_support))], None)
        }
        BinderConstruction::SubShape {
            lifecycle,
            placement,
            copy_on_change,
            claim_children,
            fuse,
            make_face,
            partial_load,
            refine,
            offset,
            context,
        } => {
            let mut values = vec![
                (
                    "BindMode",
                    integer(match lifecycle {
                        BinderLifecycle::Synchronized => 0,
                        BinderLifecycle::Frozen => 1,
                        BinderLifecycle::Detached => 2,
                    }),
                ),
                ("Relative", flag(*placement == BinderPlacement::Relative)),
                (
                    "BindCopyOnChange",
                    integer(match copy_on_change {
                        BinderCopyOnChange::Disabled => 0,
                        BinderCopyOnChange::Enabled => 1,
                        BinderCopyOnChange::Mutated => 2,
                    }),
                ),
                ("ClaimChildren", flag(*claim_children)),
                ("Fuse", flag(*fuse)),
                ("MakeFace", flag(*make_face)),
                ("PartialLoad", flag(*partial_load)),
            ];
            if !refine_stated {
                values.push(("Refine", flag(*refine)));
            }
            if let Some(offset) = offset {
                values.push((
                    "Offset",
                    NativeOption::Length(Dimension::Literal(offset.distance.into())),
                ));
                values.push((
                    "OffsetJoinType",
                    integer(match offset.join {
                        BinderOffsetJoin::Arcs => 0,
                        BinderOffsetJoin::Tangent => 1,
                        BinderOffsetJoin::Intersection => 2,
                    }),
                ));
                values.push(("OffsetFill", flag(offset.fill)));
                values.push(("OffsetOpenResult", flag(offset.open_result)));
                values.push(("OffsetIntersection", flag(offset.intersection)));
            }
            (values, context.as_ref())
        }
    }
}

fn binder_sources(
    sources: &[BinderSource],
    stated: &BTreeSet<FeatureId>,
    legacy: &BTreeMap<&FeatureId, &LegacyFeature>,
    at: Anchor,
) -> (Option<NativeOption>, bool) {
    let mut picks = Vec::new();
    let mut missing = false;
    for source in sources {
        let feature = match &source.target {
            BinderTarget::Feature { feature } if stated.contains(feature) => Some(feature),
            _ => None,
        };
        let Some(feature) = feature else {
            missing = true;
            let name = match &source.target {
                BinderTarget::Feature { feature } => {
                    legacy.get(feature).and_then(|item| item.native_ref.clone())
                }
                BinderTarget::External { object, .. } => Some(object.to_string()),
                BinderTarget::Native { reference } => Some(reference.to_string()),
            };
            let Some(name) = name else {
                return (None, true);
            };
            let names = if source.subelements.is_empty() {
                vec![name]
            } else {
                source
                    .subelements
                    .iter()
                    .map(|part| format!("{name}.{part}"))
                    .collect()
            };
            for name in names {
                let Some(name) = NonBlankString::new(name) else {
                    return (None, true);
                };
                picks.push(pick(
                    PickTarget::Native { within: None },
                    Some(NativeName {
                        codec: cadmpeg_ir::codec_id!("fcstd"),
                        value: NativeNameValue::Text(name),
                    }),
                ));
            }
            continue;
        };
        if source.subelements.is_empty() {
            picks.push(pick(PickTarget::FeatureResult(feature.clone()), None));
        } else {
            for name in &source.subelements {
                picks.push(pick(
                    PickTarget::Native {
                        within: Some(NativeOwner::Feature(feature.clone())),
                    },
                    Some(NativeName {
                        codec: cadmpeg_ir::codec_id!("fcstd"),
                        value: NativeNameValue::Text(name.clone()),
                    }),
                ));
            }
        }
    }
    if picks.is_empty() {
        return (None, missing);
    }
    let Ok(picks) = Members::new(picks) else {
        return (None, true);
    };
    (
        Some(NativeOption::OrderedSelection(Selection {
            at,
            picks: Picks::Named(picks),
            native: None,
        })),
        missing,
    )
}

fn binder_context(
    context: &BinderTarget,
    stated: &BTreeSet<FeatureId>,
    at: Anchor,
) -> Option<NativeOption> {
    let BinderTarget::Feature { feature } = context else {
        return None;
    };
    if !stated.contains(feature) {
        return None;
    }
    Some(NativeOption::Selection(Selection {
        at,
        picks: Picks::Named(
            Members::new(vec![pick(PickTarget::Feature(feature.clone()), None)]).ok()?,
        ),
        native: None,
    }))
}

fn feature_selection(
    feature: &FeatureId,
    stated: &BTreeSet<FeatureId>,
    at: Anchor,
) -> Option<NativeOption> {
    if !stated.contains(feature) {
        return None;
    }
    Some(NativeOption::Selection(Selection {
        at,
        picks: Picks::Named(
            Members::new(vec![pick(PickTarget::FeatureResult(feature.clone()), None)]).ok()?,
        ),
        native: None,
    }))
}

fn pick(target: PickTarget, native: Option<NativeName>) -> Picked {
    Picked {
        target,
        context: None,
        native,
        domain: None,
        witness: None,
        resolved: None,
    }
}
