// SPDX-License-Identifier: Apache-2.0
//! Bodies whose scale or reflection the writer states in their geometry.
//!
//! A `mapped_item` states a rigid placement by two frames, and a scale or a
//! reflection by a `cartesian_transformation_operator_3d` (ISO 10303-43). Open
//! CASCADE drops the reflection of such an operator, and ignores or inverts its
//! scale. A body under a similarity that is not a rigid motion is therefore
//! written as its image and without a placement, which every reader and every
//! schema holds. A body with a carrier that has no exact image keeps its
//! placement.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::ListedExportLoss;
use cadmpeg_ir::declared_measures::{DeclaredMeasure, DeclaredTarget};
use cadmpeg_ir::geometry::placement::image::Linear;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::dialect::StepSchema;
use crate::loss::{measure_not_written, told, StepLossCode};

mod occurrences;

/// The placement of `body` where it is a similarity that no two frames state.
fn stated_in_geometry(body: &Body) -> Option<Transform> {
    body.transform.filter(|transform| {
        !transform.is_proper_rigid() && Linear::of(*transform).similarity().is_some()
    })
}

/// `ir` with each scaled or mirrored occurrence split into a rigid placement of
/// a variant definition, each body under a scale or a reflection replaced by
/// its image, and the losses of that.
pub(crate) fn placed_bodies<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    schema: StepSchema,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), CodecError> {
    let (split, mut losses) = occurrences::placed_occurrences(ctx, ir, schema)?;
    let placements = (split.geometry.bodies.iter())
        .filter_map(|body| Some((body.id.clone(), stated_in_geometry(body)?)))
        .collect::<BTreeMap<_, _>>();
    let mut images: BTreeSet<_> = placements.keys().cloned().collect();
    let placed =
        cadmpeg_lower::placed_bodies::placed_bodies(ctx, &split, "step:writer", placements)?;
    if schema.supports_operator_3d() {
        losses.extend(placed.kept.iter().map(|(body, reason)| {
            StepLossCode::PlacementOperator.note(format!(
                "body '{body}' keeps its scale or reflection as a transformation operator, \
                 because {reason}"
            ))
        }));
    }
    losses.extend(ListedExportLoss::ValueUnwritable.note(
        "STEP",
        "drops the tolerance of these records, which the scale of their body moves out of the \
         finite range",
        placed.untoleranced,
    ));
    losses.extend(told(
        StepLossCode::ProceduralReducedToCarrier,
        "procedural definition(s)",
        "of bodies under a scale or a reflection were reduced to their placed solved carriers",
        &placed.reduced,
    ));
    for (body, _) in &placed.kept {
        images.remove(body);
    }
    let mut document = match placed.document {
        Cow::Owned(document) => Cow::Owned(document),
        Cow::Borrowed(_) => split,
    };
    let of_image = |measure: &DeclaredMeasure| {
        matches!(&measure.target, DeclaredTarget::Bodies { bodies }
            if bodies.iter().any(|body| images.contains(body)))
    };
    if document.model.declared_measures.iter().any(of_image) {
        let measures = &mut document.to_mut().model.declared_measures;
        let (dropped, own) = std::mem::take(measures).into_iter().partition(of_image);
        *measures = own;
        let reason = "a target body is written as its image under a scale or a reflection";
        losses.extend(
            dropped
                .iter()
                .map(|measure| measure_not_written(measure, reason)),
        );
    }
    Ok((document, losses))
}

#[cfg(test)]
mod tests;
