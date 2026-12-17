// SPDX-License-Identifier: Apache-2.0
//! Solid feature parameter forms.
use super::{
    axis_construction, boolean, bound, features, picks, signed, Angle, BTreeMap, Cause,
    Construction, ConstructionInput, Context, Dimension, FeatureOperation, InputReference,
    InputRole, Length, NativeOptions, OnshapeLossCode, Reading, Refusal, Relation, Source, Subject,
};
use cadmpeg_ir::design::ops::body::{
    DeleteBodies, Pattern, PatternInstances, PatternSeeds, Retention, TransformBodies,
    TransformMode, TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::dressup::Thicken;
use cadmpeg_ir::design::ops::shared::{MirrorLayout, PatternLayout};
use cadmpeg_ir::design::options::Thickness;
use cadmpeg_ir::scalar::PositiveLength;

pub(super) fn loss(kind: Option<&str>) -> Option<OnshapeLossCode> {
    Some(match kind? {
        "draft" => OnshapeLossCode::DraftFormUnsupported,
        "rib" => OnshapeLossCode::RibFormUnsupported,
        "enclose" => OnshapeLossCode::EncloseCellsUnresolved,
        "deleteBodies" => OnshapeLossCode::DeleteBodiesFormUnsupported,
        "transform" => OnshapeLossCode::TransformFormUnsupported,
        "mirror" => OnshapeLossCode::MirrorFormUnsupported,
        "thicken" => OnshapeLossCode::ThickenFormUnsupported,
        _ => return None,
    })
}

pub(super) fn unmapped(source: &Source<'_>) -> Reading<FeatureOperation> {
    Err(Refusal::form(match source.kind() {
        Some("draft") => "the draft angle sign and pull-side convention are unresolved",
        Some("rib") => "the rib merge scope and wall-side convention are unresolved",
        _ => "the enclosed cells have no containing-point selections",
    }))
}

pub(super) fn delete(source: &Source<'_>) -> Reading<FeatureOperation> {
    if !matches!(required_tag(source, "compositePartOption")?, Some("DELETE")) {
        return Err(Refusal::form(
            "composite part dissolution is outside body deletion",
        ));
    }
    source.usage.ignore_empty_queries(&["nonCompositeEntities"]);
    Ok(FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
        bodies: picks::selected(source, "entities")?,
        retain: Some(Retention::DeleteSelected),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

pub(super) fn transform(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<FeatureOperation> {
    let step = match required_tag(source, "transformType")? {
        Some("TRANSLATION_3D") => TransformStep::Components {
            frame: None,
            delta: [
                Some(bound(
                    context.owned(source, "TranslationX"),
                    source.quantity("dx", Length::new)?,
                )),
                Some(bound(
                    context.owned(source, "TranslationY"),
                    source.quantity("dy", Length::new)?,
                )),
                Some(bound(
                    context.owned(source, "TranslationZ"),
                    source.quantity("dz", Length::new)?,
                )),
            ],
        },
        Some("ROTATION") => {
            let axis = features::load(context.topology, source.ordinal, source.record)?
                .axis(source.record, "transformAxis")?;
            source.usage.account(&["transformAxis"]);
            let reverse = required_flag(source, "oppositeDirection")?;
            let angle = signed(
                source,
                "angle",
                context.owned(source, "AlongAngle"),
                || {
                    source.quantity_value("angle", |value| {
                        Angle::new(if reverse { -value } else { value })
                    })
                },
                reverse,
            )?;
            TransformStep::Rotate {
                axis: axis_construction(&axis)?,
                angle: Some(angle),
            }
        }
        _ => {
            return Err(Refusal::form(
                "transformType is outside component translation and axis rotation",
            ))
        }
    };
    let mode = if required_flag(source, "makeCopy")? {
        TransformMode::Copy {
            count: Some(Dimension::Literal(1)),
            divisions: Some(Dimension::Literal(1)),
        }
    } else {
        TransformMode::Move
    };
    Ok(FeatureOperation::TransformBodies(Box::new(
        TransformBodies {
            bodies: picks::selected(source, "entities")?,
            transformation: Transformation {
                steps: vec![step],
                resolved: None,
            },
            mode: Some(mode),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    )))
}

pub(super) fn mirror(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let seeds = match required_tag(source, "patternType")? {
        Some("PART") => {
            if required_tag(source, "operationType")? != Some("NEW") {
                return Err(Refusal::form(
                    "part mirror Boolean scope is outside the new-body form",
                ));
            }
            source.usage.account(&["defaultScope", "booleanScope"]);
            PatternSeeds::Bodies {
                bodies: picks::selected(source, "entities")?,
                join: Some(false),
            }
        }
        Some("FEATURE") => {
            if source.tag("operationType").is_some_and(|tag| tag != "NEW") {
                return Err(Refusal::form(
                    "feature mirror Boolean scope is outside the new-body form",
                ));
            }
            if features::parameter(source.record, "operationType").is_ok() {
                required_tag(source, "operationType")?;
            }
            if features::parameter(source.record, "booleanScope").is_ok_and(|row| {
                row.get("queries").is_none_or(|queries| {
                    queries.as_array().is_none_or(|queries| !queries.is_empty())
                })
            }) || features::parameter(source.record, "defaultScope")
                .is_ok_and(|_| !matches!(source.peek_flag("defaultScope"), Ok(true)))
            {
                return Err(Refusal::form("feature mirror Boolean scope is unresolved"));
            }
            source.usage.ignore_empty_queries(&["booleanScope"]);
            source
                .usage
                .ignore_value(&["defaultScope"], &super::Value::Bool(true));
            super::patterns::feature_seeds(source, context)?
        }
        Some("FACE") => PatternSeeds::Faces(picks::selected_in(
            source,
            "faces",
            context.state(source).as_deref(),
        )?),
        _ => {
            return Err(Refusal::form(
                "patternType is outside part, face, and feature mirror",
            ))
        }
    };
    let plane = Construction {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(picks::selected_in(
                source,
                "mirrorPlane",
                context.state(source).as_deref(),
            )?)),
            value: None,
            reversed: None,
        }],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: BTreeMap::new(),
    };
    Ok(FeatureOperation::Pattern(Box::new(Pattern {
        seeds,
        layout: PatternLayout::Mirror(MirrorLayout {
            plane,
            stitch_tolerance: None,
        }),
        instances: PatternInstances::Implicit(Vec::new()),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

pub(super) fn thicken(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    // CADIR Thicken has no disposition for the source sheets.
    if required_flag(source, "keepTools")? {
        return Err(Refusal::form(
            "keeping the source sheets has no typed thicken disposition",
        ));
    }
    let thickness = if required_flag(source, "midplane")? {
        source
            .usage
            .account(&["thickness1", "thickness2", "oppositeDirection"]);
        Thickness::Symmetric(bound(
            context.owned(source, "MidplaneThickness"),
            source.quantity("thickness", PositiveLength::new)?,
        ))
    } else {
        source.usage.account(&["thickness"]);
        let first = bound(
            context.owned(source, "FirstWallThickness"),
            source.quantity("thickness1", Length::new)?,
        );
        let second = bound(
            context.owned(source, "SecondWallThickness"),
            source.quantity("thickness2", Length::new)?,
        );
        let (outside, inside) = if required_flag(source, "oppositeDirection")? {
            (second, first)
        } else {
            (first, second)
        };
        Thickness::Offsets {
            outside: Some(outside),
            inside: Some(inside),
        }
    };
    if required_tag(source, "operationType")? != Some("NEW") {
        required_flag(source, "defaultScope")?;
    }
    Ok(FeatureOperation::Thicken(Box::new(Thicken {
        faces: picks::selected_in(source, "entities", context.state(source).as_deref())?,
        thickness: Some(thickness),
        boolean: Some(boolean(source)?),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

fn required_flag(source: &Source<'_>, key: &'static str) -> Reading<bool> {
    let value = features::required_boolean(source.record, key)?;
    source.usage.account(&[key]);
    Ok(value)
}

fn required_tag<'a>(source: &'a Source<'_>, key: &'static str) -> Reading<Option<&'a str>> {
    features::parameter(source.record, key)?;
    source.tag(key).map(Some).ok_or_else(|| {
        Refusal::new(
            Cause::Parameter(key.to_owned()),
            format!("parameter {key} must name a form"),
        )
    })
}
