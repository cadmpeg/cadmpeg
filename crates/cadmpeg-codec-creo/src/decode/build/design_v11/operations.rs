// SPDX-License-Identifier: Apache-2.0
//! Operations from the records the decoder reads.
//!
//! An operation is typed where the record establishes its kind. An operand the
//! record does not read has the unread form of its field, or is absent, and
//! then the operation is partial.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};

use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{Operation, TreeNode};

use super::names::Names;
use super::options;
use super::sketches::Owners;

mod class_steps;
mod curves;
mod datums;
mod dressup;
mod mirrors;
pub(super) mod selections;
mod surfacing;
mod swept;

pub(super) struct Stated<'a> {
    pub(super) frames: BTreeMap<&'a SketchId, Option<&'a FrameValue>>,
    pub(super) owners: &'a Owners<'a>,
    pub(super) names: &'a Names,
}

impl<'a> Stated<'a> {
    pub(super) fn new(
        sketches: &'a [cadmpeg_ir::design::ops::sketch::Sketch],
        owners: &'a Owners<'a>,
        names: &'a Names,
    ) -> Self {
        use cadmpeg_ir::design::ops::sketch::SketchPlane;
        Self {
            owners,
            names,
            frames: sketches
                .iter()
                .map(|sketch| {
                    let frame = match &sketch.plane {
                        SketchPlane::Placed(placement) => placement.resolved.as_ref(),
                        SketchPlane::Block => None,
                    };
                    (&sketch.id, frame)
                })
                .collect(),
        }
    }

    fn profile_frame(&self, holder: &FeatureId) -> Option<&FrameValue> {
        self.frames
            .get(self.owners.profile(holder)?)
            .copied()
            .flatten()
    }
}

pub(super) struct Projected {
    pub(super) operation: FeatureOperation,
    pub(super) partial: bool,
}

impl Projected {
    fn whole(operation: FeatureOperation) -> Self {
        Self {
            operation,
            partial: false,
        }
    }
}

fn native(kind: &str, native_options: NativeOptions) -> Result<Projected, CodecError> {
    let mut operation = FeatureOperation::try_native(
        &cadmpeg_ir::codec_id!("creo"),
        kind,
        "Creo v11 name is blank",
    )?;
    if let Some(options) = operation.native_options_mut() {
        *options = native_options;
    }
    Ok(Projected::whole(operation))
}

fn unresolved(family: OperationFamily, native_options: NativeOptions) -> Projected {
    Projected::whole(FeatureOperation::Unresolved {
        family,
        native_options,
        source_settings: NativeOptions::new(),
    })
}

pub(super) fn operation(
    record: &FeatureRecord,
    stated: &Stated<'_>,
) -> Result<Projected, CodecError> {
    let mut options = options::options(record, stated.names, stated.owners)?;
    Ok(match &record.operation {
        Operation::Sketch(_) => match stated.owners.listed_sketch(&record.id) {
            Some(sketch) => Projected::whole(FeatureOperation::Sketch(sketch.clone())),
            None => unresolved(OperationFamily::Sketch, options),
        },
        Operation::DatumPlane(frame) => datums::plane(frame.as_ref(), options),
        Operation::CoordinateSystem(frame) => datums::frame(frame.as_ref(), options),
        Operation::StoredGeometry => native("stored_geometry", options)?,
        Operation::Extrude(extrude) => swept::extrude(extrude, &record.id, stated, options),
        Operation::Revolve(revolve) => swept::revolve(revolve, &record.id, stated, options),
        Operation::Sweep(sweep) => swept::sweep(sweep, &record.id, stated, options),
        Operation::Hole(hole) => dressup::hole(hole, &record.id, stated, options)?,
        Operation::Round(round) => dressup::round(round, &record.id, stated, options),
        Operation::Chamfer(chamfer) => dressup::chamfer(chamfer, &record.id, stated, options),
        Operation::Draft { neutral } => dressup::draft(neutral, &record.id, stated, options),
        Operation::Shell {
            removed,
            thickness,
            side,
            ..
        } => dressup::shell(
            removed,
            *thickness,
            side.clone(),
            &record.id,
            stated,
            options,
        ),
        Operation::Thicken(thicken) => dressup::thicken(thicken, &record.id, stated, options),
        // A Creo merge is a knit in join mode and a mutual split in intersect
        // mode; its role codes are not read, so it stays native (§6.6 Knit).
        Operation::Merge { faces } => {
            if let Some(faces) = selections::faces(faces, &record.id, stated) {
                options.insert(options::key("faces")?, NativeOption::Selection(faces));
            }
            native("merge", options)?
        }
        Operation::Fill(_) => surfacing::fill(&record.id, stated, options),
        Operation::Wall { profile, thickness } => {
            surfacing::wall(profile, *thickness, &record.id, stated, options)?
        }
        Operation::Flange { angle } => surfacing::flange(*angle, options),
        Operation::BoundaryBlend => unresolved(OperationFamily::Loft, options),
        Operation::Intersect => curves::intersection(options),
        Operation::Mirror => unresolved(OperationFamily::Pattern, options),
        Operation::MirrorCopy(copy) => mirrors::copy(copy, &record.id, stated, options),
        Operation::TreeNode(node) => native(
            match node {
                TreeNode::Annotations => "annotations",
                TreeNode::CrossSections => "cross_sections",
                TreeNode::SolidBodies => "solid_bodies",
                TreeNode::SurfaceBodies => "surface_bodies",
            },
            options,
        )?,
        Operation::ClassStep(step) => class_steps::step(step, &record.id, stated, options)?,
        Operation::Helix(helix) => curves::helix(helix, options),
        Operation::CurveEquation { frame, .. } => {
            curves::equation(frame.as_ref(), record.native_ref.as_deref(), options)
        }
        Operation::Native { .. } => {
            match (stated.owners.listed_sketch(&record.id), &record.class) {
                (Some(sketch), _) => Projected::whole(FeatureOperation::Sketch(sketch.clone())),
                (None, Some(class)) => native(&class.to_string(), options)?,
                (None, None) => native(record.family.as_deref().unwrap_or("feature"), options)?,
            }
        }
    })
}

#[cfg(test)]
mod tests;
