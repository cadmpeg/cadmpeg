// SPDX-License-Identifier: Apache-2.0
//! Projection of class-only operations without changes to sketch ownership.

use super::super::options;
use super::{native, selections, unresolved, Projected, Stated};
use crate::decode::feature_history::class_steps::ClassStep;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::{Kept, PieceForm, Split, SplitMode, SplitTool};
use cadmpeg_ir::design::ops::swept::Rib;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Picks};

pub(super) fn step(
    value: &ClassStep,
    holder: &FeatureId,
    stated: &Stated<'_>,
    mut options: NativeOptions,
) -> Result<Projected, CodecError> {
    match value {
        ClassStep::Import { bodies, made } => {
            options.insert(options::key("made_face_ids")?, integers(made));
            Ok(Projected {
                operation: FeatureOperation::Stored {
                    bodies: (!bodies.is_empty()).then(|| bodies.clone()),
                    tessellations: Vec::new(),
                    origin: StoredOrigin::Imported {},
                    native_options: options,
                    source_settings: NativeOptions::new(),
                },
                partial: bodies.is_empty(),
            })
        }
        ClassStep::DivideSurface {
            face,
            made,
            sketch,
            both_kept,
        } => {
            options.insert(options::key("made_face_ids")?, integers(made));
            let tool = sketch.as_ref().and_then(|sketch| {
                let owner = stated.owners.owner(sketch)?;
                (owner == holder || stated.names.precedes(owner, holder)).then_some(())?;
                selections::named(vec![Picked::new(PickTarget::Sketch(sketch.clone()))])
            });
            let targets =
                selections::faces(face, holder, stated).unwrap_or_else(selections::unread);
            let partial = tool.is_none() || !both_kept || matches!(targets.picks, Picks::Unread);
            let mode = SplitMode::ByTools {
                targets: Some(targets),
                tools: SplitTool::Geometry {
                    tools: tool.unwrap_or_else(selections::unread),
                    extend: None,
                },
                method: None,
                kept: both_kept.then_some(Kept::All {
                    form: Some(PieceForm::Faces),
                }),
            };
            Ok(Projected {
                operation: FeatureOperation::Split(Box::new(Split {
                    native_options: options,
                    ..Split::new(mode)
                })),
                partial,
            })
        }
        ClassStep::SeparateRegion { face, made } => {
            options.insert(options::key("made_face_ids")?, integers(made));
            if let Some(face) = selections::faces(face, holder, stated) {
                options.insert(options::key("faces")?, NativeOption::Selection(face));
            }
            let mut projected = unresolved(OperationFamily::Split, options);
            projected.partial = true;
            Ok(projected)
        }
        ClassStep::CosmeticThread {
            faces,
            major,
            minor,
            pitch,
        } => {
            use cadmpeg_ir::design::dimension::Dimension;
            use cadmpeg_ir::design::ops::dressup::{Thread, ThreadSpec};
            let face = faces
                .as_ref()
                .and_then(|(face, _)| selections::faces(face, holder, stated))
                .unwrap_or_else(selections::unread);
            let start = faces
                .as_ref()
                .and_then(|(_, start)| selections::faces(start, holder, stated));
            let spec = ThreadSpec {
                major_diameter: major.map(Dimension::Literal),
                minor_diameter: minor.map(Dimension::Literal),
                pitch: pitch.map(Dimension::Literal),
                modeled: Some(Dimension::Literal(false)),
                ..ThreadSpec::new()
            };
            Ok(Projected {
                operation: FeatureOperation::Thread(Box::new(Thread {
                    start,
                    native_options: options,
                    ..Thread::new(face, spec)
                })),
                partial: true,
            })
        }
        ClassStep::ProfileRib { profile } => Ok(Projected {
            operation: FeatureOperation::Rib(Box::new(Rib {
                native_options: options,
                ..Rib::new(rib_profile(profile, holder, stated))
            })),
            partial: true,
        }),
        ClassStep::DesignatedArea { face, made, loops } => {
            if let Some(face) = selections::faces(face, holder, stated) {
                options.insert(options::key("faces")?, NativeOption::Selection(face));
            }
            options.insert(options::key("made_face_ids")?, integers(made));
            if let Some(loops) = loops {
                let feature = crate::identity::compose_checked(
                    &crate::identity::MODEL_FEATURE,
                    loops.feature,
                )?;
                let pick = if stated.names.lists(&feature) {
                    selections::named(vec![Picked::new(PickTarget::Feature(feature.clone()))])
                } else {
                    None
                };
                let option = pick.map_or_else(
                    || options::integer(loops.feature),
                    |mut pick| {
                        if !stated.names.precedes(&feature, holder) {
                            pick.at = Anchor::Current;
                        }
                        NativeOption::OrderedSelection(pick)
                    },
                );
                options.insert(options::key("sketch_loop_feature")?, option);
                options.insert(options::key("sketch_loop_ids")?, integers(&loops.loops));
                options.insert(
                    options::key("sketch_loop_curve_ids")?,
                    integers(&loops.curves),
                );
            }
            let mut projected = native("designated_area", options)?;
            projected.partial = !value.losses().is_empty();
            Ok(projected)
        }
    }
}

fn integers(ids: &[u32]) -> NativeOption {
    NativeOption::List(ids.iter().copied().map(options::integer).collect())
}

fn rib_profile(
    profile: &crate::decode::operation::Profile,
    holder: &FeatureId,
    stated: &Stated<'_>,
) -> cadmpeg_ir::design::selection::OrderedSelection {
    if let crate::decode::operation::Profile::Sketch(sketch) = profile {
        if stated
            .owners
            .owner(sketch)
            .is_some_and(|owner| owner == holder || stated.names.precedes(owner, holder))
        {
            if let Some(picks) =
                selections::named(vec![Picked::new(PickTarget::Sketch(sketch.clone()))])
            {
                return picks;
            }
        }
    }
    selections::profile(profile, holder, stated)
}
