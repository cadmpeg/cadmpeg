// SPDX-License-Identifier: Apache-2.0
//! Body, face, and pattern operations.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body as new;
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;

use super::{selections, swept, Projected};

pub(super) mod patterns;

pub(super) fn operation(
    value: &LegacyOperation,
    _cursor: Option<&std::cell::RefCell<selections::ReadOperands<'_>>>,
) -> Option<Projected<FeatureOperation>> {
    if !matches!(
        value,
        LegacyOperation::MoveFace { .. }
            | LegacyOperation::DeleteFace { .. }
            | LegacyOperation::MirrorShape { .. }
    ) {
        return None;
    }
    Some((|| {
        Ok(match value {
            LegacyOperation::MoveFace { faces, motion } => {
                if let cadmpeg_ir::features::direct_edit::FaceMotion::Offset { distance } = motion {
                    FeatureOperation::Offset(Box::new(cadmpeg_ir::design::ops::dressup::Offset {
                        sets: vec![cadmpeg_ir::design::ops::dressup::OffsetSet {
                            faces: selections::face(faces)?,
                            distance: Some(Dimension::Literal(*distance)),
                        }],
                        result: cadmpeg_ir::design::ops::dressup::OffsetResult::Move {},
                        join: None,
                        face_meeting: None,
                        native_options: BTreeMap::default(),
                        source_settings: BTreeMap::default(),
                    }))
                } else {
                    let step = match motion {
                        cadmpeg_ir::features::direct_edit::FaceMotion::Translate {
                            direction,
                            distance,
                        } => new::TransformStep::Translate {
                            direction: swept::direction(*direction)?,
                            distance: Some(Dimension::Literal(*distance)),
                        },
                        cadmpeg_ir::features::direct_edit::FaceMotion::Rotate {
                            axis_origin,
                            axis_dir,
                            angle,
                        } => new::TransformStep::Rotate {
                            axis: swept::axis(*axis_origin, *axis_dir)?,
                            angle: Some(Dimension::Literal(*angle)),
                        },
                        cadmpeg_ir::features::direct_edit::FaceMotion::Transform { transform } => {
                            new::TransformStep::Fixed(*transform)
                        }
                        cadmpeg_ir::features::direct_edit::FaceMotion::Offset { .. } => {
                            return Err("the offset has no rigid transformation")
                        }
                    };
                    FeatureOperation::MoveFaces(Box::new(new::MoveFaces {
                        faces: selections::face(faces)?,
                        transformation: new::Transformation {
                            steps: vec![step],
                            resolved: None,
                        },
                        native_options: BTreeMap::default(),
                        source_settings: BTreeMap::default(),
                    }))
                }
            }
            LegacyOperation::DeleteFace { faces, heal } => {
                FeatureOperation::DeleteFaces(Box::new(new::DeleteFaces {
                    faces: selections::face(faces)?,
                    heal: Some(if *heal {
                        new::Heal::Extend
                    } else {
                        new::Heal::Open
                    }),
                    native_options: BTreeMap::default(),
                    source_settings: BTreeMap::default(),
                }))
            }
            LegacyOperation::MirrorShape { .. } => {
                return Err("the mirror source has no v11 copy or replacement disposition")
            }
            _ => return Err("unhandled body operation"),
        })
    })())
}

pub(super) fn split(
    targets: cadmpeg_ir::design::selection::SetSelection,
    tools: new::SplitTool,
    kept: Option<new::Kept<Dimension<bool>>>,
) -> FeatureOperation {
    FeatureOperation::Split(Box::new(new::Split {
        mode: new::SplitMode::ByTools {
            targets: Some(targets),
            tools,
            method: Some(new::SplitMethod::Intersect),
            kept,
        },
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }))
}
