// SPDX-License-Identifier: Apache-2.0
//! A pipe or sweep stated from the record its properties stored.
//!
//! One section is a sweep. Several sections are a loft with the path as its
//! spine. A mode the sweep and the loft cannot hold stays a native option,
//! and the feature is marked.

use std::collections::BTreeMap;

use crate::design::extrude::as_profile_ref;
use crate::design::pipe::{ReadOrientation, ReadPipe, ReadTransformation, ReadTransition};
use cadmpeg_ir::design::ops::shared::Interpolation;
use cadmpeg_ir::design::ops::swept::{
    CornerTransition, Loft, LoftShape, Section, SectionForm, Spine, SpineLimits, Sweep,
    SweepControls, SweepOrientation, SweepSection,
};

use super::{
    flag, kinds, profile, stated_boolean, unread, Anchor, BodyForm, Construction, Dimension,
    Feature, FeatureOperation, FreecadLossCode, LossNote, NativeOption, SolidOutput,
};

/// The design sweep or loft of `read`, and whether a stored operand is not in it.
pub(super) fn state(
    read: &ReadPipe,
    feature: &Feature,
    ordered: bool,
    parameters: &[super::DesignParameter],
    sketches: &[super::Sketch],
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let mut sections = Vec::new();
    for section in &read.sections {
        let (selection, partial) = profile(&as_profile_ref(section), sketches, &anchor);
        if partial {
            losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                "{}: profile has no complete design projection",
                feature.id
            )));
        }
        sections.push(selection);
    }
    let orientation = read
        .orientation
        .as_ref()
        .map(|stored| orientation(stored, feature, parameters, &anchor));
    let mut native_options = BTreeMap::new();
    let mut unstated = false;
    if read.path_tangent {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:SpineTangent"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
        unstated = true;
    }
    if let Some(allow) = read.allow_multi {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:AllowMultiFace"),
            NativeOption::Bool(flag(feature, parameters, "AllowMultiFace", allow)),
        );
    }
    let mut source_settings = BTreeMap::new();
    source_settings.insert(
        cadmpeg_ir::codec_name!("fcstd:Linearize"),
        NativeOption::Bool(flag(feature, parameters, "Linearize", read.linearize)),
    );
    let multi = sections.len() >= 2;
    let section_law = match (multi, read.transformation) {
        (true, ReadTransformation::Linear) => Some(Interpolation::Linear),
        (true, ReadTransformation::Interpolation) => Some(Interpolation::Smooth),
        _ => None,
    };
    if matches!(
        read.transformation,
        ReadTransformation::SShape | ReadTransformation::Linear | ReadTransformation::Interpolation
    ) && section_law.is_none()
    {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:Transformation"),
            NativeOption::Integer(Dimension::Literal(transformation_value(
                read.transformation,
            ))),
        );
        unstated = true;
    }
    let output = SolidOutput {
        body: Some(if read.solid {
            BodyForm::Solid
        } else {
            BodyForm::Sheet
        }),
        boolean: read.boolean.map(|boolean| stated_boolean(boolean, &anchor)),
    };
    let operation = if multi {
        if let Some(transition) = read.transition {
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:Transition"),
                NativeOption::Integer(Dimension::Literal(transition_value(transition))),
            );
            unstated = true;
        }
        let path = unread(Some(read.path.as_str()), &anchor);
        FeatureOperation::Loft(Box::new(Loft {
            start: None,
            sections: sections
                .into_iter()
                .map(|selection| Section {
                    form: SectionForm::Profile(selection),
                    flip: None,
                    seam: None,
                    condition: None,
                    trim_support: None,
                    spine_point: None,
                })
                .collect(),
            end: None,
            cross: Vec::new(),
            spine: Some(Spine::Path {
                path,
                controls: Box::new(SweepControls {
                    orientation,
                    twist: None,
                    scaling: None,
                }),
            }),
            guides: Vec::new(),
            correspondence: None,
            shape: LoftShape {
                style: None,
                max_degree: None,
                rebuild: None,
                ruled: None,
                closed: None,
                relimit: None,
                merge_tangent_faces: None,
                smoothing: None,
                section_law,
            },
            output,
            native_options,
            source_settings,
        }))
    } else {
        let section = sections.pop().unwrap_or_else(|| unread(None, &anchor));
        FeatureOperation::Sweep(Box::new(Sweep {
            section: SweepSection::Profile(section),
            path: unread(Some(read.path.as_str()), &anchor),
            controls: SweepControls {
                orientation,
                twist: None,
                scaling: None,
            },
            guides: Vec::new(),
            extent: None,
            placement: None,
            limits: SpineLimits {
                start: None,
                end: None,
            },
            transition: read.transition.map(|transition| match transition {
                ReadTransition::Transformed => CornerTransition::Carried,
                ReadTransition::RightCorner => CornerTransition::Mitre,
                ReadTransition::RoundCorner => CornerTransition::Round,
            }),
            output,
            native_options,
            source_settings,
        }))
    };
    (operation, unstated)
}

fn orientation(
    stored: &ReadOrientation,
    feature: &Feature,
    parameters: &[super::DesignParameter],
    anchor: &Anchor,
) -> SweepOrientation {
    match stored {
        ReadOrientation::CorrectedFrenet => SweepOrientation::MinimumTwist,
        ReadOrientation::Frenet => SweepOrientation::Frenet,
        ReadOrientation::Fixed => SweepOrientation::Fixed,
        ReadOrientation::Binormal(direction) => {
            SweepOrientation::Direction(Construction::<kinds::Direction> {
                inputs: Vec::new(),
                resolved: Some(*direction),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved_in: BTreeMap::new(),
            })
        }
        ReadOrientation::Auxiliary {
            property,
            tangent,
            curvilinear,
        } => SweepOrientation::Curve {
            path: unread(Some(property.as_str()), anchor),
            tangent: Some(flag(feature, parameters, "AuxiliarySpineTangent", *tangent)),
            curvilinear: Some(flag(
                feature,
                parameters,
                "AuxiliaryCurvilinear",
                *curvilinear,
            )),
        },
    }
}

fn transformation_value(transformation: ReadTransformation) -> i64 {
    match transformation {
        ReadTransformation::Constant => 0,
        ReadTransformation::MultiSection => 1,
        ReadTransformation::Linear => 2,
        ReadTransformation::SShape => 3,
        ReadTransformation::Interpolation => 4,
    }
}

fn transition_value(transition: ReadTransition) -> i64 {
    match transition {
        ReadTransition::Transformed => 0,
        ReadTransition::RightCorner => 1,
        ReadTransition::RoundCorner => 2,
    }
}
