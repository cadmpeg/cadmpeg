// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeSet;

use serde_json::Value;

use super::{bound, Context};
use crate::loss::OnshapeLossCode;
use crate::reader::design::Source;
use crate::reader::features;
use crate::reader::helix::{self, Law};
use crate::reader::refusal::Reading;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature};
use cadmpeg_ir::design::ops::swept::{Helix, HelixLaw, HelixShape, HelixStart};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{PositiveLength, PositiveReal};

pub(super) fn read(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<helix::Helix> {
    helix::read(source.record, source.ordinal, context.topology, &|key| {
        source.quantity_value(key, Some)
    })
}

pub(super) fn standalone(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<FeatureOperation> {
    super::distinct_parameters(source.record)?;
    let read = read(source, context)?;
    if read.on_face {
        source.assume(
            OnshapeLossCode::HelixFaceFrameAssumed,
            helix::FACE_FRAME_ASSUMED,
        );
        source.usage.account(&["helixType", "entities"]);
        source.usage.remark(
            "helicalPitch",
            "a helix on a cylindrical face takes its height from the face, so the pitch states no value",
        );
    } else {
        source
            .usage
            .account(&["axisType", "startType", "pathType", "axis", "startPoint"]);
        if !matches!(read.law, Law::PitchTurns { .. }) {
            source.usage.account(&["endType"]);
        }
    }
    source.usage.account(&[
        "endRadToggle",
        "roundUpPitch",
        "roundUpTurns",
        "oppositeOrigin",
        "handedness",
        "oppositeDirection",
    ]);
    let length = |role, value| {
        let value = PositiveLength::new(value).ok_or("a helix length is not positive")?;
        Ok::<_, &str>(Some(bound(context.owned(source, role), value)))
    };
    let turns = |value| {
        let value = PositiveReal::new(value).ok_or("the helix turns are not positive")?;
        Ok::<_, &str>(Some(bound(context.owned(source, "Turns"), value)))
    };
    let law = match read.law {
        Law::PitchTurns { pitch, turns: n } => HelixLaw::PitchTurns {
            pitch: length("Pitch", pitch)?,
            turns: turns(n)?,
        },
        Law::HeightTurns { height, turns: n } => HelixLaw::HeightTurns {
            height: length("Height", height)?,
            turns: turns(n)?,
        },
        Law::PitchHeight { pitch, height } => HelixLaw::PitchHeight {
            pitch: length("Pitch", pitch)?,
            height: length("Height", height)?,
        },
    };
    let start = FinitePoint3::new(read.start.into()).ok_or("helix start is not finite")?;
    let definition = CurveDefinition::Helix(Helix {
        start: Some(HelixStart::Point(Construction::new(
            Vec::new(),
            Some(start),
        ))),
        hand: Some(Dimension::Literal(read.hand)),
        ..Helix::new(
            Construction::new(Vec::new(), Some(read.frame.value()?)),
            HelixShape::Helix {
                law: Some(law),
                taper: None,
            },
        )
    });
    Ok(FeatureOperation::Curve(Box::new(CurveFeature::new(
        definition,
    ))))
}

pub(super) fn swept_path(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<Option<FeatureId>> {
    let Some(owners) = source.dependencies.get("path") else {
        return Ok(None);
    };
    let owners: BTreeSet<_> = owners.values().collect();
    if owners.len() != 1 {
        return Ok(None);
    }
    let Some(helix) = context.sources.features.iter().find(|s| {
        owners
            .iter()
            .any(|owner| crate::reader::id("feature", owner) == s.id)
            && s.kind() == Some("helix")
            && s.ordinal < source.ordinal
            && s.suppressed != Some(true)
    }) else {
        return Ok(None);
    };
    for query in features::queries(source.record, "path")? {
        for leaf in crate::reader::query::resolved_leaves(query)? {
            let native = helix
                .record
                .get("featureId")
                .and_then(Value::as_str)
                .ok_or("helix feature id is missing")?;
            let operations = leaf.get("operationId").and_then(Value::as_array);
            if leaf.get("entityType").and_then(Value::as_str) != Some("EDGE")
                || !operations.is_some_and(|ids| {
                    ids.len() == 1
                        && ids[0].as_str().is_some_and(|id| {
                            [".wireOp", ".opHelix"]
                                .iter()
                                .any(|suffix| id.strip_suffix(suffix) == Some(native))
                        })
                })
            {
                return Err("helix sweep path requires an edge selection".into());
            }
        }
    }
    if source.flag("pathOppositeDirection")? {
        return Err("pathOppositeDirection is not supported on a helix path".into());
    }
    let helix = FeatureId::mint(helix.id.clone()).map_err(|_| "invalid helix feature")?;
    Ok(Some(helix))
}
