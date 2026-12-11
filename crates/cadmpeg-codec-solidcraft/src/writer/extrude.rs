// SPDX-License-Identifier: Apache-2.0
//! Lower simple extrusions of a whole sketch.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{
    DraftNeutral, Extrude, ExtrudeDirection, ExtrudeOrigin, HoleDraft,
};
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, SymmetricMeasure, Targets};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};
use cadmpeg_ir::document::CadIr;
use serde_json::Value;

use super::lower::Lineage;

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft extrude {message}"))
}

pub(super) fn record(
    ir: &CadIr,
    lineage: &Lineage,
    extrude: &Extrude,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    if extrude.loops.is_some()
        || extrude.fit.is_some()
        || extrude.outside.is_some()
        || extrude.sheet_cut.is_some()
    {
        return Err(refuse("has unsupported options"));
    }
    if !matches!(extrude.output.body, None | Some(BodyForm::Solid)) {
        return Err(refuse("has a non-solid output"));
    }
    let Picks::Named(picks) = &extrude.profile.picks else {
        return Err(refuse("has an unsupported profile"));
    };
    let [pick] = picks.as_slice() else {
        return Err(refuse("has multiple profile picks"));
    };
    let PickTarget::Sketch(sketch) = &pick.target else {
        return Err(refuse("has an unsupported profile"));
    };
    if !lineage.sketches.contains_key(sketch) {
        return Err(refuse("sketch feature has not been written"));
    }
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|s| &s.id == sketch)
        .ok_or_else(|| refuse("sketch is missing"))?;
    let sketch_id = lineage
        .features
        .get(&sketch.owner)
        .ok_or_else(|| refuse("sketch feature is missing"))?;
    let operation = match &extrude.output.boolean {
        Some(Boolean::NewBody) => "new_body",
        Some(Boolean::Apply { op, targets })
            if targets
                .as_ref()
                .is_none_or(|t| *t == Targets::unread(Anchor::Input)) =>
        {
            match op {
                BooleanOp::Join => "join",
                BooleanOp::Cut => "cut",
                BooleanOp::Intersect => "intersect",
                _ => return Err(refuse("has an unsupported boolean")),
            }
        }
        _ => return Err(refuse("has an unsupported boolean")),
    };
    let reversed = match &extrude.direction {
        None
        | Some(ExtrudeDirection::ProfileNormal {
            reversed: None | Some(Dimension::Literal(false)),
        }) => false,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        }) => true,
        _ => return Err(refuse("has an unsupported direction")),
    };
    let mut extent = json!({"direction": if reversed { "negative" } else { "positive" }});
    let dim = |d| {
        super::expr::dimension(
            Some(d),
            &lineage.parameters,
            cadmpeg_ir::scalar::Length::get,
            " mm",
        )
    };
    match &extrude.span {
        Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::Amount(_)) => {
            let Limit::Amount(second) = start.as_ref() else {
                return Err(refuse("has an unsupported start limit"));
            };
            let Limit::Amount(first) = end.as_ref() else {
                return Err(refuse("has an unsupported end limit"));
            };
            extent["distance"] = json!(dim(first)?);
            extent["distance2"] = json!(dim(second)?);
        }
        Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::AtOrigin) => {
            match end.as_ref() {
                Limit::Amount(value) => extent["distance"] = json!(dim(value)?),
                Limit::ThroughAll => {
                    extent["distance"] = json!("1 mm");
                    extent["through_all"] = json!(true);
                }
                _ => return Err(refuse("has an unsupported end limit")),
            }
        }
        Some(Span::Symmetric {
            amount: Some(value),
            measure: Some(measure),
        }) if !reversed => {
            extent["distance"] = json!(dim(value)?);
            extent["direction"] = json!("symmetric");
            extent["convention"] = json!(match measure {
                SymmetricMeasure::Total => "total_distance",
                SymmetricMeasure::PerSide => "legacy_per_side",
            });
        }
        _ => return Err(refuse("has an unsupported span")),
    }
    match &extrude.origin {
        None | Some(ExtrudeOrigin::ProfilePlane) => {}
        Some(ExtrudeOrigin::Offset(value)) => {
            let value = dim(value)?;
            extent["start_offset"] = json!(if reversed {
                format!("-({value})")
            } else {
                value
            });
        }
        _ => return Err(refuse("has an unsupported origin")),
    }
    if let Some(draft) = &extrude.draft {
        if !matches!(draft.neutral, None | Some(DraftNeutral::Origin))
            || !matches!(draft.holes, None | Some(HoleDraft::WithRegion))
            || (draft.start.is_some() && extent.get("distance2").is_none())
            || (draft.end.is_some() && draft.start.is_none() && extent.get("distance2").is_some())
        {
            return Err(refuse("has unsupported draft options"));
        }
        let angle = |value| {
            super::expr::dimension(
                Some(value),
                &lineage.parameters,
                cadmpeg_ir::scalar::Angle::get,
                " rad",
            )
            .map(|value| format!("-({value})"))
        };
        if let Some(value) = &draft.end {
            extent["taper"] = json!(angle(value)?);
        }
        if let Some(value) = &draft.start {
            extent["taper2"] = json!(angle(value)?);
        }
    }
    Ok(
        json!({"id": id, "name": name, "suppressed": suppressed, "type": "extrude", "sketch": sketch_id, "profiles": {"type": "all"}, "extent": extent, "operation": operation}),
    )
}
