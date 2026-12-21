// SPDX-License-Identifier: Apache-2.0
//! The operations of bodies and faces: combines, splits, deletions, moves,
//! scales, replacements and deformations.

use cadmpeg_ir::design::construction::kinds;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NameKind, NativeName, TopoName};
use cadmpeg_ir::design::ops::body::{
    Combine, DeleteBodies, DeleteFaces, Flex, FlexKind, Kept, MoveFaces, ReplaceFaces, Retention,
    ScaleFactors, Split, SplitMethod, SplitMode, SplitTool, TransformBodies, TransformMode,
    TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::shared::Locus;
use cadmpeg_ir::design::options::{NativeOptions, ProjectionDirection};
use cadmpeg_ir::design::selection::{
    MemberOrder, Members, NativeOwner, PickTarget, Picks, PrincipalEntity, Selection, SetSelection,
};
use cadmpeg_ir::scalar::{Angle, Length, NonZeroReal};
use cadmpeg_ir::units::UnitVector3;

use super::super::operation::principal;
use super::super::sketch::pick;
use super::picks::{named, text};
use super::sizes::{ANGLE, LENGTH};
use super::Reader;
use crate::carchive::reader::ScaleCenter;
use crate::classification::{classify, FeatureClass};
use crate::history::project::modify::body_retention_mode;
use crate::records::{self, BodyRetention, FeatureInputBodySelection};

impl Reader<'_> {
    /// The body that the body path `path` names.
    fn body<O: MemberOrder>(&mut self, path: &str) -> Option<Selection<O>> {
        let resolved = crate::resolved_features::terminations::combine_path(
            path,
            self.record,
            self.context.read.histories,
            self.context.read.lanes,
        );
        let picked = resolved
            .and_then(|resolved| {
                let producer = self.context.features.get(&resolved.producer)?.clone();
                if !self.context.precedes(&producer, &self.feature.id) {
                    return None;
                }
                for native in &resolved.dependencies {
                    if let Some(dependency) = self.context.features.get(native) {
                        self.context.name(dependency, &self.feature.id);
                    }
                }
                let mut picked = pick(PickTarget::Entity(TopoName::Generated {
                    kind: NameKind::Body,
                    feature: producer,
                    role: None,
                    generator: None,
                    index: None,
                }));
                picked.native = Some(NativeName::text(
                    cadmpeg_ir::codec_id!("sldprt"),
                    cadmpeg_core::text::NonBlankString::new(resolved.local_ids)?,
                ));
                Some(picked)
            })
            .or_else(|| text(path, None))?;
        let picks = named(std::iter::once(Some(picked)))?;
        let mut selection = self.selection(picks);
        selection.native = vec![path.to_owned()].try_into().ok();
        Some(selection)
    }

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
            Some(Ok(picks)) => self.selection(Picks::Named(picks)),
            _ => self.unread_picks("the bodies"),
        }
    }
}

pub(super) fn combine(mut reader: Reader<'_>) -> FeatureOperation {
    let stored = reader.context.read.objects.combines.get(&reader.record.id);
    let target = Some(
        stored
            .and_then(|stored| reader.body(&stored.target))
            .unwrap_or_else(|| reader.unread_picks("the target body of a combine")),
    );
    let tools = stored
        .and_then(|stored| reader.body(&stored.tools))
        .unwrap_or_else(|| reader.unread_picks("the tool bodies of a combine"));
    let op = match super::swept::source_boolean(reader.record) {
        Some(super::swept::SourceBoolean::Apply(op)) => Some(op),
        _ => None,
    };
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
    let body_split =
        reader.record.input_class.as_deref() == Some(super::super::operation::BODY_SPLIT_CLASS);
    if body_split {
        super::native_parents(reader.context, reader.feature, reader.record);
    }
    let mode = match classify(reader.record) {
        _ if body_split => {
            reader.unread("the pieces of a body split");
            SplitMode::ByTools {
                targets: Some(reader.unread_picks("the bodies of a body split")),
                tools: SplitTool::Geometry {
                    tools: reader.unread_picks("the tools of a body split"),
                    extend: None,
                },
                method: None,
                kept: None,
            }
        }
        Some(FeatureClass::SplitFace) => {
            let tool = read.objects.split_lines.get(&reader.record.id);
            if tool.is_none() {
                reader.unread("the kind of a split line");
            }
            let sketch = tool.and_then(|tool| reader.sketch(tool.as_deref()?));
            reader.unread("the direction of a split line");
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
        Some(FeatureClass::Intersect) => {
            // The bodies, surfaces and planes an intersect meets form regions; it keeps the
            // regions it does not exclude.
            reader.unread("the regions an intersect keeps");
            SplitMode::ByTools {
                targets: Some(reader.unread_picks("the bodies of an intersect")),
                tools: SplitTool::Geometry {
                    tools: reader.unread_picks("the surfaces and planes of an intersect"),
                    extend: None,
                },
                method: None,
                kept: None,
            }
        }
        Some(FeatureClass::CutWithSurface) => {
            let selections = read.faces(reader.record);
            let pair = match selections.as_slice() {
                [target, tool] => {
                    let owner = target
                        .owner
                        .and_then(|owner| reader.context.features.get(owner))
                        .filter(|owner| reader.context.precedes(owner, &reader.feature.id))
                        .cloned()
                        .map(NativeOwner::Feature);
                    let target = text(&target.path, owner)
                        .and_then(|pick| named(std::iter::once(Some(pick))))
                        .map(|picks| reader.selection(picks));
                    let tool = reader.faces([tool]);
                    target.zip(tool)
                }
                _ => None,
            };
            let (target, tool) = pair.unwrap_or_else(|| {
                (
                    reader.unread_picks("the trimmed or cut bodies"),
                    reader.unread_picks("the surface of a cut"),
                )
            });
            reader.unread("the kept side of a trim or a cut");
            SplitMode::ByTools {
                targets: Some(target),
                tools: SplitTool::Geometry {
                    tools: tool,
                    extend: None,
                },
                method: None,
                kept: None,
            }
        }
        _ => {
            let tools = reader.stored_faces("the tools of a trim");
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
        None | Some(BodyRetention::Unresolved) => stored.as_ref().and_then(|stored| stored.mode),
        stated => stated,
    };
    let retain = match mode {
        Some(BodyRetention::DeleteSelected) => Some(Retention::DeleteSelected),
        Some(BodyRetention::KeepSelected) => Some(Retention::KeepSelected),
        Some(BodyRetention::Unresolved) | None => {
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
    let holds = |kind| matches!(dimensions[..], [name] if reader.holds(name, kind));
    let (angle, distance) = (holds(&ANGLE), holds(&LENGTH));
    let step = match direction {
        _ if angle => TransformStep::Rotate {
            axis: reader.unread_construction("the axis of a face rotation"),
            angle: reader.size(&ANGLE, Angle::new, "the angle of a face rotation"),
        },
        Some(direction) if distance => TransformStep::Translate {
            direction: resolved(Some(*direction), &mut reader),
            distance: reader.size(&LENGTH, Length::new, "the distance of a face move"),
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

/// The factors of a scale that the archive walk stored in the record's
/// `ScaleFactors` property: one factor when the three are equal, else one per
/// axis.
fn scale_factors(record: &records::Feature) -> Option<ScaleFactors> {
    let text = record.properties.get("ScaleFactors")?;
    let mut parts = text.split(',').map(|part| part.parse::<f64>().ok());
    let factor = |value: Option<f64>| NonZeroReal::new(value?).map(Dimension::Literal);
    let x = factor(parts.next()?)?;
    let y = factor(parts.next()?)?;
    let z = factor(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    if x == y && y == z {
        return Some(ScaleFactors::Uniform(x));
    }
    Some(ScaleFactors::PerAxis {
        factors: [Some(x), Some(y), Some(z)],
        frame: None,
    })
}

/// The center of a scale that the archive walk stored in the record's
/// `ScaleCenter` property: the centroid of the scaled bodies or the model
/// origin.
fn scale_center(record: &records::Feature) -> Option<Locus> {
    let text = record.properties.get("ScaleCenter")?;
    let center = [ScaleCenter::Centroid, ScaleCenter::Origin]
        .into_iter()
        .find(|center| center.property() == text.as_str())?;
    Some(match center {
        ScaleCenter::Centroid => Locus::Centroid,
        ScaleCenter::Origin => Locus::Point(Box::new(principal(PrincipalEntity::Origin))),
    })
}

pub(super) fn transform(mut reader: Reader<'_>) -> FeatureOperation {
    let mode = match reader.record.properties.get("Copies") {
        Some(value) if value.trim().parse::<u32>() == Ok(0) => Some(TransformMode::Move),
        Some(_) => {
            reader.unread("the copies of a body move");
            None
        }
        None => None,
    };
    let stored = reader.body_selection().cloned();
    let step = if classify(reader.record) == Some(FeatureClass::Scale) {
        let center = scale_center(reader.record);
        match &center {
            None => reader.unread("the center of a scale"),
            Some(Locus::Centroid) => reader.out.centroid_centers.push(reader.feature.id.clone()),
            Some(Locus::Point(_)) => reader.out.origin_centers.push(reader.feature.id.clone()),
        }
        let factors = scale_factors(reader.record);
        match &factors {
            None => reader.unread("the factors of a scale"),
            Some(ScaleFactors::PerAxis { .. }) => reader.unread("the frame of a per-axis scale"),
            Some(ScaleFactors::Uniform(_)) => {}
        }
        TransformStep::Scale { center, factors }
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
        mode,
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
