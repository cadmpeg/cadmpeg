// SPDX-License-Identifier: Apache-2.0
//! Solid feature parameter forms.
use super::{
    axis_construction, boolean, features, picks, Angle, BTreeMap, Construction, ConstructionInput,
    Context, Dimension, FeatureOperation, InputReference, InputRole, Length, NativeOptions,
    OnshapeLossCode, Reading, Relation, Source, Subject,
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
    Err(match source.kind() {
        Some("draft") => "the draft angle sign and pull-side convention are unresolved",
        Some("rib") => "the rib merge scope and wall-side convention are unresolved",
        _ => "the enclosed cells have no containing-point selections",
    }
    .into())
}

pub(super) fn delete(source: &Source<'_>) -> Reading<FeatureOperation> {
    if !matches!(source.tag("compositePartOption"), None | Some("DELETE")) {
        return Err("composite part dissolution is outside body deletion".into());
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
    let step = match source.tag("transformType") {
        Some("TRANSLATION_3D") => TransformStep::Components {
            frame: None,
            delta: [
                Some(Dimension::Literal(source.quantity("dx", Length::new)?)),
                Some(Dimension::Literal(source.quantity("dy", Length::new)?)),
                Some(Dimension::Literal(source.quantity("dz", Length::new)?)),
            ],
        },
        Some("ROTATION") => {
            let axis = features::load(context.topology, source.ordinal, source.record)?
                .axis(source.record, "transformAxis")?;
            source.usage.account(&["transformAxis"]);
            let reverse = source.flag("oppositeDirection")?;
            let angle = source.quantity("angle", |value| {
                Angle::new(if reverse { -value } else { value })
            })?;
            TransformStep::Rotate {
                axis: axis_construction(&axis)?,
                angle: Some(Dimension::Literal(angle)),
            }
        }
        _ => return Err("transformType is outside component translation and axis rotation".into()),
    };
    let mode = if source.flag("makeCopy")? {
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

pub(super) fn mirror(source: &Source<'_>) -> Reading<FeatureOperation> {
    let seeds = match source.tag("patternType") {
        Some("PART") => {
            if source.tag("operationType") != Some("NEW") {
                return Err("part mirror Boolean scope is outside the new-body form".into());
            }
            source.usage.account(&["defaultScope", "booleanScope"]);
            PatternSeeds::Bodies {
                bodies: picks::selected(source, "entities")?,
                join: Some(false),
            }
        }
        Some("FACE") => PatternSeeds::Faces(picks::selected(source, "faces")?),
        _ => return Err("patternType is outside part and face mirror".into()),
    };
    let plane = Construction {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(picks::selected(
                source,
                "mirrorPlane",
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

pub(super) fn thicken(source: &Source<'_>) -> Reading<FeatureOperation> {
    // CADIR Thicken has no disposition for the source sheets.
    if source.flag("keepTools")? {
        return Err("keeping the source sheets has no typed thicken disposition".into());
    }
    let thickness = if source.flag("midplane")? {
        source
            .usage
            .account(&["thickness1", "thickness2", "oppositeDirection"]);
        Thickness::Symmetric(Dimension::Literal(
            source.quantity("thickness", PositiveLength::new)?,
        ))
    } else {
        source.usage.account(&["thickness"]);
        let first = Dimension::Literal(source.quantity("thickness1", Length::new)?);
        let second = Dimension::Literal(source.quantity("thickness2", Length::new)?);
        let (outside, inside) = if source.flag("oppositeDirection")? {
            (second, first)
        } else {
            (first, second)
        };
        Thickness::Offsets {
            outside: Some(outside),
            inside: Some(inside),
        }
    };
    Ok(FeatureOperation::Thicken(Box::new(Thicken {
        faces: picks::selected(source, "entities")?,
        thickness: Some(thickness),
        boolean: Some(boolean(source)?),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}
