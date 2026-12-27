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

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::value_unwritable;
use cadmpeg_ir::geometry::placement::image::Linear;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::loss::StepLossCode;
use crate::options::StepSchema;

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
pub(super) fn placed_bodies<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    schema: StepSchema,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), CodecError> {
    let (split, mut losses) = occurrences::placed_occurrences(ctx, ir, schema)?;
    let placements = (split.geometry.bodies.iter())
        .filter_map(|body| Some((body.id.clone(), stated_in_geometry(body)?)))
        .collect();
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
    losses.extend(value_unwritable(
        "STEP",
        "drops the tolerance of these records, which the scale of their body moves out of the \
         finite range",
        placed.untoleranced,
    ));
    if !placed.reduced.is_empty() {
        let reduced = placed.reduced.iter().map(String::as_str);
        losses.push(StepLossCode::ProceduralReducedToCarrier.note(format!(
            "{} procedural definition(s) of bodies under a scale or a reflection were reduced to \
             their placed solved carriers: {}",
            placed.reduced.len(),
            reduced.collect::<Vec<_>>().join(", ")
        )));
    }
    let document = match placed.document {
        Cow::Owned(document) => Cow::Owned(document),
        Cow::Borrowed(_) => split,
    };
    Ok((document, losses))
}

#[cfg(test)]
mod tests;
