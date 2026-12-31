// SPDX-License-Identifier: Apache-2.0
//! The part's sketches and their constraints (§6.1).

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{kinds, Construction, Relation};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ops::sketch::{Planar, Sketch, SketchConstraint, SketchPlane, SketchSolve};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::native::native_record_id;

use super::binding::shapes::input;
use super::selections::{self, Reach};
use crate::operation::Target;
use crate::sketch_record::{ConstraintRecord, SketchFrame, SketchRecord};

/// The design sketch of `record`. Its plane lies on `support` and has the
/// frame the decoder reads. A plane with neither has one input whose picks are
/// unread (§5.8).
pub(super) fn sketch(
    record: &SketchRecord,
    owner: Option<&cadmpeg_ir::design::ids::FeatureId>,
    support: Option<&Target>,
    native_options: NativeOptions,
    status: EvaluationStatus,
    reach: Reach<'_>,
) -> Result<Sketch, CodecError> {
    let frame = record.frame.and_then(SketchFrame::design);
    let inputs = match (support, &frame) {
        (Some(support), _) => vec![input(support, Relation::Coincident, None, reach)?],
        (None, Some(_)) => Vec::new(),
        (None, None) => {
            selections::unread_construction::<kinds::Frame>(reach.place.anchor()).inputs
        }
    };
    Ok(Sketch {
        name: record.name.clone(),
        native_options,
        native_ref: native_record_id(record.native_ref.clone()),
        ..Sketch::new(
            record.id.clone(),
            owner.unwrap_or(&record.feature).clone(),
            SketchPlane::Placed(Box::new(Construction {
                inputs,
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: frame,
                resolved_in: BTreeMap::default(),
            })),
            SketchSolve::new(status),
        )
    })
}

pub(super) fn constraint(record: &ConstraintRecord) -> SketchConstraint<Planar> {
    SketchConstraint {
        native_ref: record.native_ref.clone().and_then(native_record_id),
        ..SketchConstraint::new(
            record.id.clone(),
            record.sketch.clone(),
            record.relation.clone(),
        )
    }
}
