// SPDX-License-Identifier: Apache-2.0
//! The operations of bodies and faces: combines, splits, deletions, moves,
//! scales, replacements and deformations.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::kinds;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::{
    Combine, DeleteBodies, DeleteFaces, Flex, FlexKind, Kept, MoveFaces, ReplaceFaces, Retention,
    ScaleFactors, Split, SplitMethod, SplitMode, SplitTool, TransformBodies, TransformStep,
    Transformation,
};
use cadmpeg_ir::design::options::{NativeOptions, ProjectionDirection};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picks, Selection, SetSelection,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::operation_settings::BodyRetentionMode;
use cadmpeg_ir::units::UnitVector3;

use super::super::sketch::pick;
use super::Reader;
use crate::classification::{classify, FeatureClass};
use crate::history::literals::{parse_angle_rad, parse_dimension_length_mm};
use crate::history::project::modify::body_retention_mode;
use crate::records::FeatureInputBodySelection;

/// The body that the body path `path` names.
fn body<O: MemberOrder>(path: &str) -> Option<Selection<O>> {
    let mut picked = pick(PickTarget::Native { within: None });
    picked.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Text(NonBlankString::new(path)?),
    });
    Some(Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(vec![picked]).ok()?),
        native: None,
    })
}

impl Reader<'_> {
    /// The body selection the record stores, where its lanes hold one.
    fn body_selection(&self) -> Option<&FeatureInputBodySelection> {
        let mut selections = self
            .context
            .read
            .lanes
            .iter()
            .flat_map(|lane| &lane.body_selections)
            .filter(|selection| selection.feature_ref == self.record.id);
        let selection = selections.next()?;
        selections.next().is_none().then_some(selection)
    }

    /// The bodies of `selection`, each by its feature-local identifier.
    fn bodies(&mut self, selection: Option<&FeatureInputBodySelection>) -> SetSelection {
        let picks = selection.map(|selection| {
            selection
                .local_body_ids
                .iter()
                .map(|id| {
                    let mut picked = pick(PickTarget::Native { within: None });
                    picked.native = Some(super::super::names::native(&[*id]));
                    picked
                })
                .collect()
        });
        match picks.map(Members::new) {
            Some(Ok(picks)) => Selection {
                at: Anchor::Input,
                picks: Picks::Named(picks),
                native: None,
            },
            _ => self.unread_picks("the bodies"),
        }
    }
}

pub(super) fn combine(mut reader: Reader<'_>) -> FeatureOperation {
    let stored = reader.context.read.objects.combines.get(&reader.record.id);
    let target = stored.and_then(|stored| body(&stored.target));
    if target.is_none() {
        reader.unread("the target body of a combine");
    }
    let tools = stored
        .and_then(|stored| body(&stored.tools))
        .unwrap_or_else(|| reader.unread_picks("the tool bodies of a combine"));
    let op = stored.and_then(|stored| stored.operation.clone());
    if op.is_none() {
        reader.unread("the combination of a combine");
    }
    FeatureOperation::Combine(Box::new(Combine {
        target,
        tools,
        op,
        tools_after: None,
        new_component: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn split(mut reader: Reader<'_>) -> FeatureOperation {
    let read = reader.context.read;
    let mode = match classify(reader.record) {
        Some(FeatureClass::SplitFace) => {
            let tool = read.objects.split_lines.get(&reader.record.id);
            if tool.is_none() {
                reader.unread("the kind of a split line");
            }
            let sketch = tool.and_then(|tool| reader.sketch(tool.as_deref()?));
            let method = sketch.is_some().then(|| {
                let direction = ProjectionDirection::SketchNormal;
                SplitMethod::Project(Box::new(direction))
            });
            let tools = sketch.unwrap_or_else(|| reader.unread_picks("the tool of a split line"));
            SplitMode::ByTools {
                targets: Some(reader.stored_faces("the faces of a split line")),
                tools: SplitTool::Geometry {
                    tools,
                    extend: None,
                },
                method,
                kept: Some(Kept::All { form: None }),
            }
        }
        class => {
            let operand = if class == Some(FeatureClass::CutWithSurface) {
                "the surface of a cut"
            } else {
                "the tools of a trim"
            };
            let tools = reader.stored_faces(operand);
            reader.unread("the kept side of a trim or a cut");
            SplitMode::ByTools {
                targets: Some(reader.unread_picks("the trimmed or cut bodies")),
                tools: SplitTool::Geometry {
                    tools,
                    extend: None,
                },
                method: None,
                kept: None,
            }
        }
    };
    FeatureOperation::Split(Box::new(Split {
        mode,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn delete_bodies(mut reader: Reader<'_>) -> FeatureOperation {
    let stored = reader.body_selection().cloned();
    let mode = match body_retention_mode(reader.record) {
        None | Some(BodyRetentionMode::Unresolved) => {
            stored.as_ref().and_then(|stored| stored.mode)
        }
        stated => stated,
    };
    let retain = match mode {
        Some(BodyRetentionMode::DeleteSelected) => Some(Retention::DeleteSelected),
        Some(BodyRetentionMode::KeepSelected) => Some(Retention::KeepSelected),
        Some(BodyRetentionMode::Unresolved) | None => {
            reader.unread("which bodies a body deletion keeps");
            None
        }
    };
    FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
        bodies: reader.bodies(stored.as_ref()),
        retain,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn delete_faces(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("how a face deletion closes the gap");
    FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
        faces: reader.stored_faces("the deleted faces"),
        heal: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn replace_faces(mut reader: Reader<'_>) -> FeatureOperation {
    FeatureOperation::ReplaceFaces(Box::new(ReplaceFaces {
        faces: reader.unread_picks("the replaced faces"),
        replacement: reader.unread_picks("the replacing faces"),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// A move of faces: a translation along the direction the record stores, or
/// a rotation where its dimension is an angle.
pub(super) fn move_faces(mut reader: Reader<'_>) -> FeatureOperation {
    let direction = reader
        .context
        .read
        .objects
        .face_moves
        .get(&reader.record.id);
    let dimensions = reader.dimensions();
    let angle = matches!(&dimensions[..], [(_, text)] if parse_angle_rad(text).is_some());
    let distance = matches!(&dimensions[..], [(_, text)]
        if !angle && parse_dimension_length_mm(text).is_some());
    let step = match direction {
        _ if angle => TransformStep::Rotate {
            axis: reader.unread_construction("the axis of a face rotation"),
            angle: reader.size(
                Quantity::ANGLE,
                parse_angle_rad,
                "the angle of a face rotation",
            ),
        },
        Some(direction) if distance => TransformStep::Translate {
            direction: resolved(
                UnitVector3::normalized_nonzero((*direction).into()),
                &mut reader,
            ),
            distance: reader.size(
                Quantity::LENGTH,
                parse_dimension_length_mm,
                "the distance of a face move",
            ),
        },
        _ => {
            reader.unread("the motion of a face move");
            TransformStep::Native(cadmpeg_core::nonblank_literal!("sldprt:move-face"))
        }
    };
    FeatureOperation::MoveFaces(Box::new(MoveFaces {
        faces: reader.stored_faces("the moved faces"),
        transformation: Transformation {
            steps: vec![step],
            resolved: None,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// The direction of an unread reference that the record stores as `value`.
fn resolved(value: Option<UnitVector3>, reader: &mut Reader<'_>) -> Construction<kinds::Direction> {
    let mut direction = reader.unread_construction("the direction reference of a face move");
    direction.resolved = value;
    direction
}

pub(super) fn transform(mut reader: Reader<'_>) -> FeatureOperation {
    let stored = reader.body_selection().cloned();
    let step = if classify(reader.record) == Some(FeatureClass::Scale) {
        reader.unread("the center and the factors of a scale");
        TransformStep::Scale {
            center: None,
            factors: None::<ScaleFactors>,
        }
    } else {
        match reader
            .context
            .read
            .objects
            .body_moves
            .get(&reader.record.id)
        {
            Some(delta) => TransformStep::Components {
                frame: None,
                delta: delta.map(|distance| Some(Dimension::Literal(distance))),
            },
            None => {
                reader.unread("the motion of a body move");
                TransformStep::Native(cadmpeg_core::nonblank_literal!("sldprt:move-body"))
            }
        }
    };
    FeatureOperation::TransformBodies(Box::new(TransformBodies {
        bodies: reader.bodies(stored.as_ref()),
        transformation: Transformation {
            steps: vec![step],
            resolved: None,
        },
        mode: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn flex(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("the deformation and the trim planes of a flex");
    FeatureOperation::Flex(Box::new(Flex {
        bodies: reader.unread_picks("the bodies of a flex"),
        frame: reader.unread_construction("the frame of a flex"),
        trims: [None, None],
        kind: FlexKind::Native(cadmpeg_core::nonblank_literal!("sldprt:flex")),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}
