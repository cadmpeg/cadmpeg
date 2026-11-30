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
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::{sketches, Source};
use crate::design::binder::{
    ReadBindMode, ReadBinderForm, ReadBinderSource, ReadBinderTarget, ReadCopyOnChange,
};
use crate::design::body::ReadImportFormat;
use crate::design::dressup::ReadOffsetJoin;
use crate::design::feature::ReadFeature;
use crate::design::operand::ReadTarget;
use crate::design::operation::ReadOperation;
use crate::design::stored::StoredParameter;
use crate::loss::FreecadLossCode;

pub(super) fn project(
    features: &mut [Feature],
    read: &BTreeMap<&FeatureId, &ReadFeature>,
    targets: &sketches::Targets,
    parameters: &[DesignParameter],
    stored_parameters: &[StoredParameter],
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) {
    let stated = features
        .iter()
        .map(|feature| feature.id.clone())
        .collect::<BTreeSet<_>>();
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
        let mut omitted = Vec::new();
        let anchor = |ids: &[&FeatureId]| {
            let links = ids
                .iter()
                .map(|id| {
                    if *id == &feature.id {
                        return None;
                    }
                    Some((read.get(*id)?.object.clone(), Vec::new()))
                })
                .collect::<Option<Vec<_>>>()?;
            sketches::anchor(targets, &feature.id, &links)
        };
        let operation = &source_feature.operation;
        if let ReadOperation::Native(parameters) = operation {
            for (name, value) in parameters {
                if (name.as_str() == "Refine" && refine.is_some())
                    || (name.as_str() == "FuzzyTolerance" && fuzzy_stated)
                    || (name.as_str() == "Suppressed" && suppressed.is_some())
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
        } else {
            match operation {
                ReadOperation::Binder(binder) => {
                    let sources = &binder.sources;
                    let (values, context) = binder_values(&binder.form, refine.is_some());
                    for (name, value) in values {
                        if !insert(
                            native_options,
                            &feature.id,
                            name,
                            Some(value),
                            &by_owner,
                            &stored_parameters,
                        ) {
                            omitted.push(name.to_owned());
                        }
                    }
                    if !sources.is_empty() {
                        let ids = sources
                            .iter()
                            .filter_map(|source| match &source.target {
                                ReadBinderTarget::Feature(feature) if stated.contains(feature) => {
                                    Some(feature)
                                }
                                _ => None,
                            })
                            .collect::<Vec<_>>();
                        let (selection, missing) = match anchor(&ids) {
                            Some(at) => binder_sources(sources, &stated, read, at),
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
                            ReadBinderTarget::Feature(feature) => anchor(&[feature]),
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
                ReadOperation::Import(import) => {
                    let format = match import.format {
                        ReadImportFormat::Step => "step",
                        ReadImportFormat::Iges => "iges",
                        ReadImportFormat::Brep => "brep",
                    };
                    for (name, value) in [
                        ("FileName", text(import.path.clone())),
                        ("format", text(format.to_owned())),
                    ] {
                        if !insert(
                            native_options,
                            &feature.id,
                            name,
                            value,
                            &by_owner,
                            &stored_parameters,
                        ) {
                            omitted.push(name.to_owned());
                        }
                    }
                }
                ReadOperation::FeatureBase(source) => {
                    if let Some(selection) =
                        anchor(&[source]).and_then(|at| feature_selection(source, &stated, at))
                    {
                        native_options
                            .insert(cadmpeg_ir::codec_name!("fcstd:BaseFeature"), selection);
                    } else {
                        omitted.push("BaseFeature".to_owned());
                    }
                }
                ReadOperation::Refine(selection) | ReadOperation::Reverse(selection) => {
                    let target = match selection.links.as_slice() {
                        [Some(link)] if link.subelements.is_empty() => link
                            .target
                            .as_ref()
                            .map(ReadTarget::feature)
                            .filter(|target| read.contains_key(*target)),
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
                ReadOperation::Spreadsheet | ReadOperation::Body(_) | ReadOperation::Stored => {}
                _ => omitted.push("operation operands".to_owned()),
            }
        }
        for (name, value) in &source_feature.state {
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

fn binder_values(
    form: &ReadBinderForm,
    refine_stated: bool,
) -> (Vec<(&'static str, NativeOption)>, Option<&ReadBinderTarget>) {
    let flag = |value| NativeOption::Bool(Dimension::Literal(value));
    let integer = |value| NativeOption::Integer(Dimension::Literal(value));
    match form {
        ReadBinderForm::Shape { trace_support } => {
            (vec![("TraceSupport", flag(*trace_support))], None)
        }
        ReadBinderForm::SubShape(read) => {
            let mut values = vec![
                (
                    "BindMode",
                    integer(match read.mode {
                        ReadBindMode::Synchronized => 0,
                        ReadBindMode::Frozen => 1,
                        ReadBindMode::Detached => 2,
                    }),
                ),
                ("Relative", flag(read.relative)),
                (
                    "BindCopyOnChange",
                    integer(match read.copy_on_change {
                        ReadCopyOnChange::Disabled => 0,
                        ReadCopyOnChange::Enabled => 1,
                        ReadCopyOnChange::Mutated => 2,
                    }),
                ),
                ("ClaimChildren", flag(read.claim_children)),
                ("Fuse", flag(read.result.fuse)),
                ("MakeFace", flag(read.result.make_face)),
                ("PartialLoad", flag(read.partial_load)),
            ];
            if !refine_stated {
                values.push(("Refine", flag(read.result.refine)));
            }
            if let Some(offset) = &read.offset {
                values.push((
                    "Offset",
                    NativeOption::Length(Dimension::Literal(offset.distance.into())),
                ));
                values.push((
                    "OffsetJoinType",
                    integer(match offset.join {
                        ReadOffsetJoin::Arc => 0,
                        ReadOffsetJoin::Tangent => 1,
                        ReadOffsetJoin::Intersection => 2,
                    }),
                ));
                values.push(("OffsetFill", flag(offset.fill)));
                values.push(("OffsetOpenResult", flag(offset.open_result)));
                values.push(("OffsetIntersection", flag(offset.intersection)));
            }
            (values, read.context.as_ref())
        }
    }
}

fn binder_sources(
    sources: &[ReadBinderSource],
    stated: &BTreeSet<FeatureId>,
    read: &BTreeMap<&FeatureId, &ReadFeature>,
    at: Anchor,
) -> (Option<NativeOption>, bool) {
    let mut picks = Vec::new();
    let mut missing = false;
    for source in sources {
        let feature = match &source.target {
            ReadBinderTarget::Feature(feature) if stated.contains(feature) => Some(feature),
            _ => None,
        };
        let Some(feature) = feature else {
            missing = true;
            let name = match &source.target {
                ReadBinderTarget::Feature(feature) => {
                    read.get(feature).map(|item| item.object.clone())
                }
                ReadBinderTarget::External { object, .. } => Some(object.to_string()),
                ReadBinderTarget::Native(reference) => Some(reference.to_string()),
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
    context: &ReadBinderTarget,
    stated: &BTreeSet<FeatureId>,
    at: Anchor,
) -> Option<NativeOption> {
    let ReadBinderTarget::Feature(feature) = context else {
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
