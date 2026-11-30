// SPDX-License-Identifier: Apache-2.0
//! A pipe or sweep stated from the record its properties stored.
//!
//! One section is a sweep. Several sections are a loft with the path as its
//! spine. A mode the sweep and the loft cannot hold stays a native option,
//! and the feature is marked.

use std::collections::BTreeMap;

use crate::design::pipe::{ReadOrientation, ReadPipe, ReadTransformation, ReadTransition};
use cadmpeg_ir::design::ops::swept::{
    CornerTransition, Loft, LoftShape, Section, SectionForm, Spine, SpineLimits, Sweep,
    SweepControls, SweepOrientation, SweepSection,
};

use super::{
    kinds, stated_boolean, unread, BodyForm, Construction, Dimension, FeatureOperation, LossNote,
    NativeOption, SolidOutput, Stating,
};

/// The design sweep or loft of `read`, and whether a stored operand is not in it.
pub(super) fn state(
    read: &ReadPipe,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let used = if read.unused_sections.is_some() {
        &read.sections[..1]
    } else {
        &read.sections[..]
    };
    let mut sections = Vec::new();
    for section in used {
        let (selection, partial) = stating.profile(section);
        if partial {
            stating.note(&["profile"], losses);
        }
        sections.push(selection);
    }
    let orientation = read
        .orientation
        .as_ref()
        .map(|stored| orientation(stored, stating));
    let mut native_options = BTreeMap::new();
    let mut source_settings = BTreeMap::new();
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
            NativeOption::Bool(stating.flag("AllowMultiFace", allow)),
        );
    }
    if let Some(linearize) = read.linearize {
        source_settings.insert(
            cadmpeg_ir::codec_name!("fcstd:Linearize"),
            NativeOption::Bool(stating.flag("Linearize", linearize)),
        );
    }
    let scaling = match read.transformation {
        ReadTransformation::Constant | ReadTransformation::MultiSection => None,
        ReadTransformation::Linear => Some(2),
        ReadTransformation::SShape => Some(3),
        ReadTransformation::Interpolation => Some(4),
    };
    if let Some(scaling) = scaling {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:Transformation"),
            NativeOption::Integer(Dimension::Literal(scaling)),
        );
        unstated = true;
    }
    if let Some(property) = &read.unused_sections {
        source_settings.insert(
            cadmpeg_ir::codec_name!("fcstd:Sections"),
            NativeOption::OrderedSelection(unread(Some(property), &stating.anchor)),
        );
    }
    let output = SolidOutput {
        body: Some(if read.solid {
            BodyForm::Solid
        } else {
            BodyForm::Sheet
        }),
        boolean: read
            .boolean
            .map(|boolean| stated_boolean(boolean, &stating.anchor)),
    };
    let operation = if sections.len() > 1 {
        if let Some(transition) = read.transition {
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:Transition"),
                NativeOption::Integer(Dimension::Literal(transition_value(transition))),
            );
            unstated = true;
        }
        let path = unread(Some(read.path.property.as_str()), &stating.anchor);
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
                section_law: None,
            },
            output,
            native_options,
            source_settings,
        }))
    } else {
        let section = sections
            .pop()
            .unwrap_or_else(|| unread(None, &stating.anchor));
        FeatureOperation::Sweep(Box::new(Sweep {
            section: SweepSection::Profile(section),
            path: unread(Some(read.path.property.as_str()), &stating.anchor),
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

fn orientation(stored: &ReadOrientation, stating: &Stating<'_>) -> SweepOrientation {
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
            path,
            tangent,
            curvilinear,
        } => SweepOrientation::Curve {
            path: unread(Some(path.property.as_str()), &stating.anchor),
            tangent: Some(stating.flag("AuxiliarySpineTangent", *tangent)),
            curvilinear: Some(stating.flag("AuxiliaryCurvilinear", *curvilinear)),
        },
    }
}

fn transition_value(transition: ReadTransition) -> i64 {
    match transition {
        ReadTransition::Transformed => 0,
        ReadTransition::RightCorner => 1,
        ReadTransition::RoundCorner => 2,
    }
}
